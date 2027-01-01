// Advanced: coin control in Pay (U-03 D7, QT-067…075). Which coins pay (any, fully mixed only,
// or a selection with dash-qt's summary), the fee (a confirmation target or a custom rate) and
// where change goes. Pay's "Advanced" folds it away; nothing changes until the user picks something.
// No choice moves what is around it: the coin list opens as its own sheet, and the fee's and the
// change's fields are always in place, off until their choice is made. A phone shows each of the
// three as a row with its value, opening its own sheet.

import { useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { errorMessage } from "../../api/errorText";
import type { CoinSelectionSummary, FeePolicy, NetworkInfo, SummaryRecipient } from "../../api/generated/types";
import { useBackend, useFeePolicy, useUtxos } from "../../api/queries";
import { useCoinJoinAsked } from "../../app/coinJoinAsked";
import { device } from "../../app/device";
import { useUi } from "../../app/ui";
import { useCompact } from "../../app/layout";
import { AddressLine } from "../../components/AddressLine";
import { Chevron, ChoiceOnPhone, SwitchInput, useRowFit } from "../../components/adaptive";
import { DashButton } from "../../components/basics";
import { Sheet } from "../../components/sheet";
import { useDebounced } from "../../app/useDebounced";
import { CoinSummary, CoinTable } from "../../components/coins";
import { SearchField } from "../../components/SearchField";
import { LoadingState } from "../../components/history";
import { exact } from "../../format/amount";
import { useDisplay } from "../../format/display";
import { t as tr, useT } from "../../i18n";
import { phoneFee, useChosenSummary, usePhoneFiat } from "./form";
import { DEFAULT_TARGET_BLOCKS, feeMode, notPayable, notShieldable, outpointKey, outpointOf, selectAllCoins, type Advanced, type CoinChoice } from "./model";
import { sortCoins, type CoinSort } from "../../tools/coins";
import { SelectMenu } from "../../components/SelectMenu";
import { PasteButton } from "../../components/PasteButton";

/** Dash's target block interval: 2.5 minutes. */
const BLOCK_MINUTES = 2.5;

const COIN_CHOICES: { id: CoinChoice; readonly title: string }[] = (["any", "mixed", "selected"] as const).map((id) => ({
  id,
  get title() {
    return tr(`pay.coins.choice.${id}`);
  },
}));

/** What the Dash wallet may pay a Shielded address with: Mixed is its own source in From. */
const ROUTE_COIN_CHOICES = COIN_CHOICES.filter((c) => c.id !== "mixed");

/** How long a confirmation target waits ("15 minutes"). */
function targetTime(blocks: number): string {
  const minutes = blocks * BLOCK_MINUTES;
  const hours = +(minutes / 60).toFixed(1);
  return minutes < 60 ? tr("pay.coins.minutes", { minutes, count: minutes }) : tr("pay.coins.hours", { hours, count: hours });
}

export function targetTitle(blocks: number): string {
  return tr("pay.coins.target", { time: targetTime(blocks), blocks: String(blocks), count: blocks });
}

/** Why a typed custom rate cannot be used, or `null` when it can. */
function rateProblem(rate: number | null | undefined, policy: FeePolicy, unit: string): string | null {
  if (rate === null || rate === undefined) return tr("pay.coins.rateMissing");
  if (rate < policy.minRelayPerKb) return tr("pay.coins.rateMin", { rate: exact(policy.minRelayPerKb, false), unit });
  if (rate > policy.maxCustomPerKb) return tr("pay.coins.rateMax", { rate: exact(policy.maxCustomPerKb, false), unit });
  return null;
}

/** What the summary's kept room holds, unseen, while no coin is chosen. */
const NO_SUMMARY: CoinSelectionSummary = { quantity: 0, amount: 0, bytes: 0, fee: 0, afterFee: 0, change: 0, changeToFee: false, insufficientFunds: false, refusal: null, feeTolerancePerInput: 0, unavailable: [] };

/** What can be wrong with a payment from the chosen coins. */
const COIN_PROBLEMS = ["pay.error.outpointUnavailable", "pay.coins.insufficient", "pay.error.tooSmallAfterFee", "pay.error.txTooLarge"] as const;

function Coins({ walletId, network, advanced, onChange, recipients, plain = false }: Props) {
  const t = useT();
  const b = useBackend();
  const utxos = useUtxos(walletId, true);
  // The plain list is a payment's to a Shielded address, which takes fewer coins.
  const why = plain ? notShieldable : notPayable;
  const selected = new Set(advanced.selected);
  const shown = useDisplay(network);
  const [search, setSearch] = useState("");
  const [sort, setSort] = useState<CoinSort>({ column: "amount", ascending: false });
  const fee = feeMode(advanced);
  const changeAddress = advanced.changeAddress?.trim() || null;
  const summed = !plain && advanced.selected.length > 0 && !!fee;
  const summary = useQuery({
    queryKey: ["coins", walletId, "summary", advanced.selected, recipients, changeAddress, fee] as const,
    queryFn: () => b.coinSelectionSummary(walletId, advanced.selected.map(outpointOf), true, recipients, changeAddress, fee!),
    enabled: summed,
  });
  // Whether a payment takes the coins doesn't hang on the fee, which may still be missing.
  const chosen = useChosenSummary(walletId, advanced.selected, !plain).data;
  // A chosen coin that is spent meanwhile has no row to untick: it goes with the next change.
  const listed = useMemo(() => new Set(utxos.data?.map((u) => outpointKey(u.outpoint))), [utxos.data]);
  const gone = advanced.selected.some((key) => !listed.has(key));
  const choose = (keys: string[]) => onChange({ ...advanced, selected: keys.filter((key) => listed.has(key)) });
  const toggle = (key: string, on: boolean) => choose(on ? [...advanced.selected, key] : advanced.selected.filter((k) => k !== key));
  const visible = useMemo(() => {
    if (!utxos.data) return [];
    const query = search.trim().toLocaleLowerCase();
    const filtered = query === "" ? utxos.data : utxos.data.filter((u) => [u.address, u.label ?? "", outpointKey(u.outpoint), shown.exact(u.amount), shown.full(u.amount)].some((value) => value.toLocaleLowerCase().includes(query)));
    return sortCoins(filtered, sort, why);
  }, [search, shown, sort, utxos.data, why]);
  const all = selectAllCoins(visible, advanced.selected, why);
  // With no row to tick or untick, the button still clears the chosen coins that are gone.
  const clears = all.next === null && gone;
  if (utxos.isPending) return <LoadingState testId="coins-loading" text={t("pay.coins.loading")} />;
  if (utxos.isError) return <p className="form-problem">{t("pay.coins.loadFailed", { error: errorMessage(utxos.error) })}</p>;
  if (utxos.data.length === 0 && !gone) return <p className="placeholder-note">{t("pay.coins.none")}</p>;
  const s = summed ? summary.data : undefined;
  const problem = gone || chosen?.unavailable.length || s?.unavailable.length ? "pay.error.outpointUnavailable" : s?.refusal ? (`pay.error.${s.refusal}` as const) : s?.insufficientFunds ? "pay.coins.insufficient" : null;
  // The summary and every problem it can have keep their room while there is none to show: Done, under them, never
  // moves as an answer arrives, so a press on it that spans one still lands.
  return (
    <>
      <div className="coins-toolbar">
        <SearchField value={search} onChange={setSearch} label={t("pay.coins.search")} testId="coins-search" />
        <DashButton variant="tintedGray" size="small" data-testid="coins-select-all" onClick={() => choose(all.next ?? advanced.selected)} disabled={all.next === null && !gone}>
          {all.none || clears ? t("pay.coins.selectNone") : t("pay.coins.selectAll")}
        </DashButton>
      </div>
      {utxos.data.length === 0 ? (
        plain && <p className="form-problem">{t("pay.error.outpointUnavailable")}</p>
      ) : visible.length === 0 ? (
        <p className="placeholder-note">{t("pay.coins.noMatches")}</p>
      ) : (
        <CoinTable why={why} coins={visible} shown={shown} selected={selected} onToggle={toggle} sort={{ column: sort.column, ascending: sort.ascending, onSort: (column) => setSort(sort.column === column ? { column, ascending: !sort.ascending } : { column, ascending: column !== "amount" }) }} />
      )}
      {!plain && (
        <>
          <CoinSummary summary={s ?? NO_SUMMARY} shown={shown} unseen={!s} />
          <div className="keeps-room">
            {COIN_PROBLEMS.map((key) => (
              <p key={key} className="form-problem coin-insufficient" data-testid={key === problem ? "coin-insufficient" : undefined} data-unseen={key !== problem || undefined}>
                {t(key)}
              </p>
            ))}
          </div>
        </>
      )}
    </>
  );
}

/** The chosen coins a payment takes in a few words ("3 coins · 1.20 DASH"), `null` before any is chosen.
 * Counted as the list's summary counts them. */
function useChosenCoins(walletId: string, network: NetworkInfo, keys: readonly string[]): string | null {
  const chosenText = useChosenText(network);
  const summary = useChosenSummary(walletId, keys);
  if (keys.length === 0 || !summary.data) return null;
  return chosenText(summary.data.quantity, summary.data.amount);
}

function useChosenText(network: NetworkInfo) {
  const shown = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  return (count: number, duffs: number) => tr("pay.coins.chosen", { count, amount: discreet ? shown.masked() : shown.briefWithUnit(duffs) });
}

/** As [`useChosenCoins`], for a payment to a Shielded address: which coins its lock takes is another
 * rule, and its form says when a chosen one cannot pay. */
function useRouteCoinsChosen(walletId: string, network: NetworkInfo, keys: readonly string[]): string | null {
  const utxos = useUtxos(walletId, keys.length > 0);
  const chosenText = useChosenText(network);
  if (keys.length === 0 || !utxos.data) return null;
  const chosen = new Set(keys);
  const coins = utxos.data.filter((u) => chosen.has(outpointKey(u.outpoint)));
  if (coins.length === 0) return null;
  return chosenText(coins.length, coins.reduce((sum, u) => sum + u.amount, 0));
}

/** The coin list as its own sheet, full height on a phone; Done closes it. */
function CoinsSheet(props: Props & { onClose: () => void }) {
  const t = useT();
  return (
    <Sheet title={t("pay.coins.choose")} width="large" testId="coins-sheet" onClose={props.onClose}>
      <div className="coins-sheet-body">
        <Coins {...props} />
      </div>
      <div className="sheet-actions">
        <DashButton variant="filledBlue" size="large" data-testid="coins-done" onClick={props.onClose}>
          {t("pay.coins.done")}
        </DashButton>
      </div>
    </Sheet>
  );
}

function FeeFields({ advanced, onChange, network, onSettled }: Props & { onSettled?: (settled: boolean) => void }) {
  const t = useT();
  const b = useBackend();
  const policy = useFeePolicy();
  // A sheet mounts this anew each time it opens: the rate already chosen comes back.
  const [text, setText] = useState(() => (advanced.fee.kind === "custom" && advanced.fee.duffsPerKb !== null ? exact(advanced.fee.duffsPerKb, false) : ""));
  const custom = useDebounced(text.trim(), 300);
  const id = useId();
  const parsed = useQuery({ queryKey: ["parseAmount", "dash", custom], queryFn: () => b.parseAmount(custom, "dash"), enabled: custom !== "", staleTime: Infinity });
  const p = policy.data;
  const rate = parsed.data;
  const isCustom = advanced.fee.kind === "custom";
  const rangeProblem = custom === "" || parsed.isPending || !p ? null : rateProblem(rate, p, network.unitName);
  const problem = isCustom ? rangeProblem : null;
  // Still typing (`text` ahead of the debounced `custom`) or parsing: the old rate must not be
  // the one Review confirms.
  const settled = custom === text.trim() && !parsed.isPending;
  const good = settled && rate !== null && rate !== undefined && rangeProblem === null && custom !== "" ? rate : null;
  // The parsed rate goes up once it settles; `null` holds the payment until it is valid.
  useEffect(() => {
    if (advanced.fee.kind === "custom" && advanced.fee.duffsPerKb !== good) onChange({ ...advanced, fee: { kind: "custom", duffsPerKb: good } }, true);
  }, [advanced, good, onChange]);
  // A phone's Done waits for a rate that can be used.
  useEffect(() => onSettled?.(!isCustom || good !== null), [onSettled, isCustom, good]);
  const targets = p?.targets ?? [{ targetBlocks: DEFAULT_TARGET_BLOCKS, duffsPerKb: 0 }];
  return (
    <fieldset className="radio-group fee-fields" data-testid="fee-choice">
      <legend>{t("pay.coins.fee")}</legend>
      <label className="radio-row">
        <input
          type="radio"
          name={`${id}-fee`}
          checked={advanced.fee.kind === "recommended"}
          onChange={() => onChange({ ...advanced, fee: { kind: "recommended", targetBlocks: DEFAULT_TARGET_BLOCKS } })}
        />
        {t("pay.coins.recommended")}
      </label>
      <span className="inline-field fee-fields-detail">
        <span id={`${id}-target`}>{t("pay.coins.targetLabel")}</span>
        <SelectMenu
          label={t("pay.coins.targetLabel")}
          labelledBy={`${id}-target`}
          testId="fee-target"
          disabled={isCustom}
          value={advanced.fee.kind === "recommended" ? advanced.fee.targetBlocks : DEFAULT_TARGET_BLOCKS}
          options={targets.map((c) => ({ value: c.targetBlocks, label: targetTitle(c.targetBlocks) }))}
          onChange={(targetBlocks) => onChange({ ...advanced, fee: { kind: "recommended", targetBlocks } })}
        />
      </span>
      <label className="radio-row">
        <input
          type="radio"
          name={`${id}-fee`}
          data-testid="fee-custom"
          checked={isCustom}
          onChange={() => onChange({ ...advanced, fee: { kind: "custom", duffsPerKb: good } })}
        />
        {t("pay.coins.custom")}
      </label>
      <span className="inline-field-column fee-fields-detail">
        <label className="inline-field" htmlFor={`${id}-rate`}>
          {t("pay.coins.rate", { unit: network.unitName })}
        </label>
        <input
          id={`${id}-rate`}
          data-testid="fee-rate"
          value={text}
          disabled={!isCustom}
          inputMode="decimal"
          placeholder={p ? exact(p.minRelayPerKb, false) : ""}
          aria-invalid={!!problem}
          aria-describedby={problem ? `${id}-rate-error` : undefined}
          onChange={(e) => {
            setText(e.target.value);
            onChange(advanced);
          }}
        />
        <span className="field-error-slot">
          {problem && (
            <span id={`${id}-rate-error`} className="field-error">
              {problem}
            </span>
          )}
        </span>
      </span>
    </fieldset>
  );
}

function ChangeFields({ advanced, onChange, paste = false }: Props & { paste?: boolean }) {
  const t = useT();
  const id = useId();
  const custom = advanced.changeAddress !== null;
  return (
    <div className="change-choice">
      <label className="checkbox-row">
        <SwitchInput
          data-testid="change-custom"
          checked={custom}
          onChange={(e) => onChange({ ...advanced, changeAddress: e.target.checked ? "" : null })}
        />
        {t("pay.coins.customChange")}
      </label>
      <span className="inline-field-column change-choice-field">
        <label className="sr-only" htmlFor={id}>
          {t("pay.coins.changeAddress")}
        </label>
        <input
          id={id}
          className="verbatim"
          data-testid="change-address"
          disabled={!custom}
          value={advanced.changeAddress ?? ""}
          placeholder={t("pay.coins.changePlaceholder")}
          spellCheck={false}
          onChange={(e) => onChange({ ...advanced, changeAddress: e.target.value })}
        />
        {paste && (device.info.capabilities.pasteText || device.info.capabilities.pasteButton) && (
          <PasteButton
            className="dash-button dash-button-tintedBlue dash-button-small"
            data-testid="change-paste"
            disabled={!custom}
            label={t("pay.coins.paste")}
            onText={(text) => text && onChange({ ...advanced, changeAddress: text })}
          />
        )}
      </span>
    </div>
  );
}

interface Props {
  trezor?: boolean;
  walletId: string;
  network: NetworkInfo;
  advanced: Advanced;
  /** `settled`: what was typed before has been read, and nothing was set just now. */
  onChange: (a: Advanced, settled?: boolean) => void;
  /** Who the payment goes to, once every amount parses: coin control's summary pays them. */
  recipients: SummaryRecipient[];
  /** The coin list without dash-qt's summary: the payment is no ordinary transaction, and its fee is not that one's. */
  plain?: boolean;
}

function CoinChoices(props: Props & { chosen: string | null; onChoose: () => void; choices?: typeof COIN_CHOICES }) {
  const t = useT();
  const { advanced, onChange, chosen, onChoose, choices = COIN_CHOICES } = props;
  const id = useId();
  return (
    <fieldset className="radio-group" data-testid="coin-choice">
      <legend>{t("pay.coins.payWith")}</legend>
      {choices.filter((c) => !props.trezor || c.id !== "mixed").map((c) => (
        <span key={c.id} className="coin-choice-row">
          {/* A press on the choice (its dot or its words) opens the coins; arrow keys and the click a
              label passes to its radio (detail 0) only choose (Choose coins opens them). */}
          <label className="radio-row" onClick={(e) => c.id === "selected" && e.detail > 0 && onChoose()}>
            <input
              type="radio"
              name={`${id}-coins`}
              data-testid={`coin-choice-${c.id}`}
              checked={advanced.coins === c.id}
              onChange={() => onChange({ ...advanced, coins: c.id })}
            />
            {c.title}
          </label>
          {c.id === "selected" && (
            <span className="coin-choice-chosen" data-hidden={advanced.coins !== "selected" || undefined}>
              {chosen && <span data-testid="coin-chosen">{chosen}</span>}
              <DashButton variant="tintedGray" size="small" data-testid="coin-choose" disabled={advanced.coins !== "selected"} onClick={onChoose}>
                {t("pay.coins.choose")}
              </DashButton>
            </span>
          )}
        </span>
      ))}
    </fieldset>
  );
}

/** A phone's row of Advanced: the choice's name, its value, a chevron; it opens its sheet. */
function SheetRow({ title, value, testId, onOpen, disabled = false }: { title: string; value: ReactNode; testId: string; onOpen: () => void; disabled?: boolean }) {
  const row = useRef<HTMLButtonElement>(null);
  useRowFit(row, true, 1);
  return (
    <button
      ref={row}
      type="button"
      className="settings-row choice-row ph-item ph-row"
      data-testid={testId}
      aria-haspopup="dialog"
      disabled={disabled}
      onClick={() => {
        device.haptic("selection");
        onOpen();
      }}
    >
      <span className="choice-row-title ph-item-title">{title}</span>
      <span className="choice-row-value ph-item-value">{value}</span>
      <Chevron className="choice-row-chevron ph-item-chevron" />
    </button>
  );
}

function feeValue(advanced: Advanced, unit: string): string {
  if (advanced.fee.kind === "recommended") return targetTime(advanced.fee.targetBlocks);
  return advanced.fee.duffsPerKb === null ? tr("pay.coins.custom") : tr("pay.coins.feeCustom", { rate: exact(advanced.fee.duffsPerKb, false).replace(/\.?0+$/, ""), unit });
}

function PhoneAdvanced(props: Props & { fee: number | null }) {
  const t = useT();
  const { walletId, network, advanced, onChange } = props;
  const shown = useDisplay(network);
  const fiat = usePhoneFiat(true);
  const [open, setOpen] = useState<"coins" | "fee" | "change" | null>(null);
  const [feeSettled, setFeeSettled] = useState(true);
  const chosen = useChosenCoins(walletId, network, advanced.selected);
  const asked = useCoinJoinAsked(walletId);
  const close = () => setOpen(null);
  return (
    <div className="coin-control coin-control-rows ph-group" data-testid="pay-advanced">
      <ChoiceOnPhone
        title={t("pay.coins.payWith")}
        choices={COIN_CHOICES.filter((c) => c.id !== "mixed" || (!props.trezor && (advanced.coins === "mixed" || asked))).map((c) => ({ value: c.id, label: c.title, testId: `coin-choice-${c.id}` }))}
        current={advanced.coins}
        testId="coin-choice-row"
        onPick={(coins) => {
          onChange({ ...advanced, coins });
          if (coins === "selected") setOpen("coins");
        }}
      >
        {null}
      </ChoiceOnPhone>
      <SheetRow title={t("pay.coins.coinsRow")} value={advanced.coins === "selected" ? (chosen ?? "") : t("pay.coins.coinsAutomatic")} testId="coin-choose" disabled={advanced.coins !== "selected"} onOpen={() => setOpen("coins")} />
      <SheetRow title={t("pay.coins.feeRow")} value={feeValue(advanced, network.unitName)} testId="fee-row" onOpen={() => setOpen("fee")} />
      <SheetRow
        title={t("pay.coins.changeAddress")}
        value={advanced.changeAddress === null ? t("pay.coins.changeAutomatic") : advanced.changeAddress.trim() === "" ? t("pay.coins.custom") : <AddressLine address={advanced.changeAddress.trim()} />}
        testId="change-row"
        onOpen={() => setOpen("change")}
      />
      {open === "coins" && <CoinsSheet {...props} onClose={close} />}
      {open === "fee" && (
        <Sheet title={t("pay.coins.fee")} width="small" testId="fee-sheet" onClose={close}>
          <FeeFields {...props} onSettled={setFeeSettled} />
          <p className="fee-sheet-line" data-testid="fee-sheet-line">
            {props.fee === null ? "" : t("pay.form.networkFee", { amount: phoneFee(props.fee, shown, fiat) })}
          </p>
          <div className="sheet-actions">
            <DashButton variant="filledBlue" size="large" data-testid="fee-done" disabled={!feeSettled} onClick={close}>
              {t("pay.coins.done")}
            </DashButton>
          </div>
        </Sheet>
      )}
      {open === "change" && (
        <Sheet title={t("pay.coins.changeAddress")} width="small" testId="change-sheet" onClose={close}>
          <ChangeFields {...props} paste />
          <div className="sheet-actions">
            <DashButton variant="filledBlue" size="large" data-testid="change-done" onClick={close}>
              {t("pay.coins.done")}
            </DashButton>
          </div>
        </Sheet>
      )}
    </div>
  );
}

function WindowAdvanced(props: Props) {
  const [choosing, setChoosing] = useState(false);
  const chosen = useChosenCoins(props.walletId, props.network, props.advanced.selected);
  return (
    <div className="coin-control" data-testid="pay-advanced">
      <CoinChoices {...props} chosen={chosen} onChoose={() => setChoosing(true)} />
      {choosing && <CoinsSheet {...props} onClose={() => setChoosing(false)} />}
      <FeeFields {...props} />
      <ChangeFields {...props} />
    </div>
  );
}

/** Coin control where only the coins are chosen: the Dash wallet paying a Shielded address, whose
 * lock has its own fee and returns its change to the wallet. */
export function RouteCoins(props: Props) {
  const t = useT();
  const compact = useCompact();
  const { walletId, network, advanced, onChange } = props;
  const [choosing, setChoosing] = useState(false);
  const chosen = useRouteCoinsChosen(walletId, network, advanced.selected);
  const selected = advanced.coins === "selected";
  return (
    <div className={compact ? "coin-control coin-control-rows ph-group" : "coin-control"} data-testid="pay-route-coin-control">
      {compact ? (
        <>
          <ChoiceOnPhone
            title={t("pay.coins.payWith")}
            choices={ROUTE_COIN_CHOICES.map((c) => ({ value: c.id, label: c.title, testId: `coin-choice-${c.id}` }))}
            current={advanced.coins}
            testId="coin-choice-row"
            onPick={(coins) => {
              onChange({ ...advanced, coins });
              if (coins === "selected") setChoosing(true);
            }}
          >
            {null}
          </ChoiceOnPhone>
          <SheetRow title={t("pay.coins.coinsRow")} value={selected ? (chosen ?? "") : t("pay.coins.coinsAutomatic")} testId="coin-choose" disabled={!selected} onOpen={() => setChoosing(true)} />
        </>
      ) : (
        <CoinChoices {...props} choices={ROUTE_COIN_CHOICES} chosen={chosen} onChoose={() => setChoosing(true)} />
      )}
      {choosing && <CoinsSheet {...props} plain onClose={() => setChoosing(false)} />}
    </div>
  );
}

/** `fee`: what the payment's fee comes to now (duffs), said under a phone's fee choice. */
export function CoinControl(props: Props & { fee?: number | null }) {
  const compact = useCompact();
  return compact ? <PhoneAdvanced {...props} fee={props.fee ?? null} /> : <WindowAdvanced {...props} />;
}
