// Settings ▸ CoinJoin (U-06 D11, QT-046): dash-qt's Options ▸ CoinJoin for the network. The two
// boxes apply as they change, the numbers with one Save (checked against `coinjoin_limits`
// first), Restore defaults (after a confirmation). The ranges and defaults are the engine's.

import { useEffect, useId, useState, type FormEvent } from "react";
import type { CoinJoinLimits, CoinJoinSettings, NetworkInfo } from "../../api/generated/types";
import { useBackend, useWallets } from "../../api/queries";
import { useCompact } from "../../app/layout";
import { useUi } from "../../app/ui";
import { ActionOnPhone, ChoiceOnPhone, StepperOnPhone, SwitchRow } from "../../components/adaptive";
import type { VectorName } from "../../components/icons/vector";
import { DashButton } from "../../components/basics";
import { QuestionSheet } from "../../components/sheet";
import { checkSettings, CoinJoinText, formOf, settingsFailureText, type FormField, type SettingsForm } from "../../coinjoin/model";
import { RETURN_COPY, returnToCoreFor } from "../../coinjoin/move";
import { useCoinJoinAmount, useCoinJoinLimits, useCoinJoinSettings, useCoinJoinView, useMaskedAmount, useOneMixButton, useSaveCoinJoinSettings } from "../../coinjoin/queries";
import { formatLocale, t, useT } from "../../i18n";
import { useModel } from "../../onboarding/model";
import { ReturnToCoreSheet } from "../coinjoin/ReturnToCoreSheet";
import { Done, Hint, pendingText, Problem, SettingsCard } from "./parts";

const fields = (): { field: FormField; label: string; hint?: string }[] => [
  { field: "rounds", label: CoinJoinText.mixingRounds, hint: CoinJoinText.mixingRoundsTip },
  { field: "targetAmountDash", label: CoinJoinText.targetBalance },
  { field: "maxSessions", label: CoinJoinText.parallelSessions },
  { field: "denomsGoal", label: t("common.labelled", { label: CoinJoinText.inputsPerDenomination, value: CoinJoinText.denomsTarget }) },
  { field: "denomsHardCap", label: t("common.labelled", { label: CoinJoinText.inputsPerDenomination, value: CoinJoinText.denomsMaximum }) },
];

const NONE: Partial<CoinJoinSettings> = {};

/** A phone's values for the fields a stepper would take too long to reach: round steps inside the
 * engine's range, and the one in the form when it is none of them. */
const PRESETS: Partial<Record<FormField, number[]>> = {
  targetAmountDash: [10, 100, 1_000, 10_000, 100_000],
  denomsGoal: [25, 50, 100, 250, 500],
  denomsHardCap: [100, 300, 500, 1_000, 5_000],
};

function presets(field: FormField, kept: number[], [min, max]: [number, number]): number[] {
  const steps = (PRESETS[field] ?? []).filter((n) => n >= min && n <= max);
  return [...new Set([...steps, ...kept.filter(Number.isSafeInteger)])].sort((a, b) => a - b);
}

const range = (field: FormField, l: CoinJoinLimits): [number, number] =>
  field === "rounds" ? [l.minRounds, l.maxRounds] : field === "maxSessions" ? [l.minSessions, l.maxSessions] : field === "targetAmountDash" ? [l.minAmountDash, l.maxAmountDash] : [l.minDenoms, l.maxDenoms];

export function CoinJoinTab({ network }: { network: NetworkInfo }) {
  const settings = useCoinJoinSettings();
  const limits = useCoinJoinLimits();
  const t = useT();
  const oneMix = useOneMixButton();
  if (!settings.data || !limits.data)
    return (
      <SettingsCard title={t("settings.coinjoin.title")} testId="settings-coinjoin-loading">
        <Hint>{pendingText(settings.isError ? settings : limits)}</Hint>
      </SettingsCard>
    );
  return (
    <>
      {/* A phone says what CoinJoin holds once, on the CoinJoin page with its way back, and turns
          mixing on there: this page keeps the knobs (screen-level phone branch). */}
      {!oneMix && <HeldCoinsCard network={network} />}
      <CoinJoinForm current={settings.data} limits={limits.data} onOff={!oneMix} />
    </>
  );
}

/** Held CoinJoin coins recovery card on Settings ▸ CoinJoin for the active wallet. */
function HeldCoinsCard({ network }: { network: NetworkInfo }) {
  const walletId = useUi((s) => s.walletId);
  const wallets = useWallets();
  const wallet = wallets.data?.find((w) => w.walletId === walletId) ?? wallets.data?.[0];
  if (!wallet || wallet.watchOnly) return null;
  return <HeldCoinsWalletCard key={wallet.walletId} walletId={wallet.walletId} network={network} />;
}

function HeldCoinsWalletCard({ walletId, network }: { walletId: string; network: NetworkInfo }) {
  useT();
  const b = useBackend();
  const { status } = useCoinJoinView(walletId, network);
  const flow = returnToCoreFor(b, walletId);
  useModel(flow);
  const plain = useCoinJoinAmount(network);
  const masked = useMaskedAmount(network);
  const shownAmount = (duffs: number) => masked ?? plain(duffs);
  const held = status?.balances.heldFromMixing ?? 0;
  if (status?.unavailable?.kind === "watchOnly") return null;
  if (!(held > 0 || flow.open || flow.running || flow.step === "done")) return null;
  return (
    <SettingsCard title={RETURN_COPY.settingsTitle} testId="settings-coinjoin-return">
      {held > 0 && (
        <p className="field-hint settings-hint" data-testid="settings-coinjoin-held-note">
          {RETURN_COPY.cardHeld(shownAmount(held))}
        </p>
      )}
      <div className="card-actions">
        <DashButton variant="tintedBlue" data-testid="settings-coinjoin-return-open" onClick={() => flow.begin()}>
          {RETURN_COPY.open}
        </DashButton>
      </div>
      <ReturnToCoreSheet flow={flow} network={network} />
    </SettingsCard>
  );
}

function CoinJoinForm({ current, limits, onOff }: { current: CoinJoinSettings; limits: CoinJoinLimits; onOff: boolean }) {
  const t = useT();
  const save = useSaveCoinJoinSettings();
  const id = useId();
  const FIELDS = fields();
  /** The fields as typed; the rest show the saved values. */
  const [edits, setEdits] = useState<Partial<SettingsForm>>({});
  const [wrong, setWrong] = useState<FormField | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  /** One write at a time: a second answer could arrive first (U-04 D36). */
  const [saving, setSaving] = useState(false);
  const [restoring, setRestoring] = useState(false);
  /** A box as clicked, until the engine refuses it or the read after the write reaches this form
   * (U-04 D36). That read comes through CoinJoinTab a render after the write resolves (the query
   * notifies on a timeout): clearing on the answer alone flipped the box back for a frame. */
  const [turning, setTurning] = useState(NONE);
  useEffect(() => setTurning(NONE), [current]);
  const shown = { ...current, ...turning };
  const saved = formOf(current);
  const form = { ...saved, ...edits };
  /** What Save writes: Parallel sessions is not saved while multi-session is off (D11). */
  const effective = current.multiSession ? form : { ...form, maxSessions: saved.maxSessions };
  const checked = checkSettings(effective, current, limits);
  /** Cancel: text that differs from the saved values. Save: such text that would change a value,
   * or that it would refuse (so it can say why); "04" for 4 is no change. */
  const edited = FIELDS.some(({ field }) => effective[field] !== saved[field]);
  const changed = edited && ("field" in checked || FIELDS.some(({ field }) => checked.ok[field] !== current[field]));

  /** Resolves to whether the engine took `next`; a refusal shows its message. */
  const write = async (next: CoinJoinSettings) => {
    setSaving(true);
    setProblem(null);
    setDone(null);
    try {
      await save(next);
      return true;
    } catch (e) {
      setProblem(settingsFailureText(e));
      return false;
    } finally {
      setSaving(false);
    }
  };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if ("field" in checked) {
      setWrong(checked.field);
      setDone(null);
      return setProblem(checked.text);
    }
    void write(checked.ok).then((ok) => {
      if (!ok) return;
      setEdits({});
      setDone(CoinJoinText.saved);
    });
  };

  const restore = () =>
    void write(limits.defaults).then((ok) => {
      if (!ok) return;
      setEdits({});
      setWrong(null);
      setDone(CoinJoinText.saved);
    });
  const compact = useCompact();
  const restoreRow = (
    <ActionOnPhone variant="tintedGray" chevron={false} link data-testid="settings-coinjoin-restore" disabled={saving} onClick={() => setRestoring(true)}>
      {CoinJoinText.restoreDefaults}
    </ActionOnPhone>
  );

  const box = (testId: string, label: string, on: boolean, patch: (on: boolean) => Partial<CoinJoinSettings>, icon: VectorName) => (
    <div className="coinjoin-setting">
      <SwitchRow
        icon={icon}
        tone="deep"
        data-testid={testId}
        checked={on}
        disabled={saving}
        onChange={(e) => {
          const p = patch(e.target.checked);
          setTurning(p);
          void write({ ...current, ...p }).then((ok) => {
            if (!ok) return setTurning(NONE);
            if (p.multiSession !== false) return;
            // Parallel sessions went off with it: what was typed there is dropped.
            setEdits(({ maxSessions: _, ...rest }) => rest);
            setWrong((w) => (w === "maxSessions" ? null : w));
          });
        }}
      >
        {label}
      </SwitchRow>
    </div>
  );

  return (
    <>
      <SettingsCard title={t("settings.coinjoin.title")} testId="settings-coinjoin">
        {onOff && box("settings-coinjoin-enabled", CoinJoinText.enableFeatures, shown.enabled, (enabled) => ({ enabled }), "coinJoin")}
        {box("settings-coinjoin-multisession", CoinJoinText.multiSession, shown.multiSession, (multiSession) => ({ multiSession }), "layers")}
      </SettingsCard>
      <SettingsCard title={t("settings.coinjoin.mixing")} testId="settings-coinjoin-mixing">
        <form className="coinjoin-settings-form" noValidate onSubmit={submit}>
          {FIELDS.map(({ field, label, hint }) => {
            // Parallel sessions is off without multi-session, and shows the saved value.
            const off = field === "maxSessions" && !shown.multiSession;
            const text = off ? saved.maxSessions : form[field];
            const typed = (value: string) => {
              setEdits((d) => ({ ...d, [field]: value }));
              setWrong(null);
              setProblem(null);
              setDone(null);
            };
            const input = (
              <div className="form-field">
                <label htmlFor={`${id}-${field}`}>{label}</label>
                <input
                  id={`${id}-${field}`}
                  data-testid={`settings-coinjoin-${field}`}
                  inputMode="numeric"
                  autoComplete="off"
                  value={text}
                  disabled={off}
                  aria-invalid={wrong === field ? true : undefined}
                  aria-describedby={hint ? `${id}-${field}-hint` : undefined}
                  onChange={(e) => typed(e.target.value)}
                />
                {hint && <Hint id={`${id}-${field}-hint`}>{hint}</Hint>}
              </div>
            );
            // A phone steps the small numbers and picks the large ones from a list.
            const [min, max] = range(field, limits);
            return field in PRESETS ? (
              <ChoiceOnPhone
                key={field}
                title={label}
                choices={presets(field, [Number(text), Number(saved[field])], [min, max]).map((n) => ({ value: n, label: n.toLocaleString(formatLocale(undefined)), testId: `settings-coinjoin-${field}-${n}` }))}
                current={Number(text)}
                onPick={(n) => typed(String(n))}
                note={hint}
                testId={`settings-coinjoin-${field}-row`}
              >
                {input}
              </ChoiceOnPhone>
            ) : (
              <StepperOnPhone key={field} title={label} note={hint} value={Number(text)} min={min} max={max} onChange={(n) => typed(String(n))} disabled={off} testId={`settings-coinjoin-${field}-row`}>
                {input}
              </StepperOnPhone>
            );
          })}
          <Problem text={problem} testId="settings-coinjoin-problem" />
          <Done text={done} testId="settings-coinjoin-done" />
          <div className="card-actions">
            <DashButton type="submit" variant="tintedBlue" data-testid="settings-coinjoin-save" disabled={!changed || saving}>
              {t("common.save")}
            </DashButton>
            {edited && (
              <DashButton
                variant="tintedGray"
                data-testid="settings-coinjoin-revert"
                onClick={() => {
                  setEdits({});
                  setWrong(null);
                  setProblem(null);
                }}
              >
                {t("common.cancel")}
              </DashButton>
            )}
          </div>
        </form>
        {!compact && restoreRow}
      </SettingsCard>
      {/* A phone's Restore defaults is an action of its own, in a group of its own. */}
      {compact && (
        <section className="card-l1 settings-card" data-testid="settings-coinjoin-restore-card">
          {restoreRow}
        </section>
      )}
      {restoring && (
        <QuestionSheet
          title={CoinJoinText.restoreTitle}
          text={CoinJoinText.restoreMessage}
          confirm={t("settings.coinjoin.restore")}
          testId="settings-coinjoin-restore-sheet"
          confirmTestId="settings-coinjoin-restore-confirm"
          onConfirm={restore}
          onClose={() => setRestoring(false)}
        />
      )}
    </>
  );
}
