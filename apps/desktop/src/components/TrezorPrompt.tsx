import { useEffect, useId, useLayoutEffect, useRef, useState, type FormEvent } from "react";
import { answerTrezorPrompt, closeTrezorPrompts, useTrezorPrompt, type ShownTrezorPrompt } from "../api/trezorPrompt";
import { CaptureGuard, useUi } from "../app/ui";
import { useT } from "../i18n";
import { DashButton, VisuallyHidden } from "./basics";
import { Sheet } from "./sheet";
import { hiddenWalletAnswer, passphraseProblem, PIN_GRID, PIN_MAX, PinEntry, type PassphraseProblem } from "./trezorEntry";
import { useEmptied } from "../app/emptiedField";

export function TrezorPromptHost() {
  const prompt = useTrezorPrompt();
  const route = useUi((s) => s.route);
  const tool = useUi((s) => s.route === "tools" ? s.toolsTab : null);
  const wallet = useUi((s) => s.walletId);
  useLayoutEffect(() => closeTrezorPrompts, [route, tool, wallet]);
  if (!prompt) return null;
  if (prompt.kind === "pairAddress") return <PairAddress prompt={prompt} />;
  return <TrezorPromptSheet key={`${prompt.operationId}:${prompt.promptId}`} prompt={prompt} />;
}

function PairAddress({ prompt }: { prompt: Extract<ShownTrezorPrompt, { kind: "pairAddress" }> }) {
  const t = useT();
  // Acknowledge rendering only. The device still needs the user's approval.
  useEffect(() => answerTrezorPrompt(prompt, ""), [prompt]);
  return (
    <Sheet title={t("onboarding.hardware.checkTitle")} width="small" testId="trezor-compare" onClose={closeTrezorPrompts}>
      <p className="sheet-text">{t("onboarding.hardware.check")}</p>
      <p className="address-full trezor-address" dir="ltr" data-testid="hardware-address">{prompt.address}</p>
      <DashButton variant="tintedGray" fill data-testid="hardware-cancel" onClick={closeTrezorPrompts}>{t("common.cancel")}</DashButton>
    </Sheet>
  );
}

function TrezorPromptSheet({ prompt }: { prompt: ShownTrezorPrompt }) {
  const t = useT();
  const cancel = () => answerTrezorPrompt(prompt, null);
  return (
    <Sheet
      title={t(prompt.kind === "pin" ? "onboarding.hardware.prompt.pinTitle" : "onboarding.hardware.prompt.passphraseTitle")}
      width="small"
      testId="trezor-prompt"
      onClose={cancel}
    >
      {prompt.kind === "pin" ? <PinPad prompt={prompt} onCancel={cancel} /> : <HiddenWalletForm prompt={prompt} />}
    </Sheet>
  );
}

function PinPad({ prompt, onCancel }: { prompt: ShownTrezorPrompt; onCancel: () => void }) {
  const t = useT();
  const [entry] = useState(() => new PinEntry());
  const [count, setCount] = useState(0);
  useEffect(() => () => entry.clear(), [entry]);
  const press = (position: number) => {
    if (entry.press(position)) setCount(entry.count);
  };
  const backspace = () => {
    if (entry.backspace()) setCount(entry.count);
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    const positions = entry.take();
    setCount(0);
    if (positions) answerTrezorPrompt(prompt, positions);
  };
  return (
    <form className="secret-form trezor-pin" data-testid="trezor-pin" onSubmit={submit}>
      <p className="sheet-text">{t("onboarding.hardware.prompt.pinText")}</p>
      <div className="trezor-pin-entered">
        <p className="trezor-pin-dots" data-testid="trezor-pin-entered" data-count={count} aria-live="polite">
          {Array.from({ length: count }, (_, index) => <span aria-hidden="true" key={index} />)}
          <VisuallyHidden>{count ? t("onboarding.hardware.prompt.pinEntered", { count }) : t("onboarding.hardware.prompt.pinNone")}</VisuallyHidden>
        </p>
        <button type="button" className="trezor-erase" aria-label={t("onboarding.hardware.prompt.backspace")} data-testid="trezor-pin-backspace" disabled={count === 0} onClick={backspace}>
          <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
            <path d="M9 5h11a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H9l-7-7zM12 9l6 6m0-6-6 6" />
          </svg>
        </button>
      </div>
      <div className="trezor-pin-grid" dir="ltr" role="group" aria-label={t("onboarding.hardware.prompt.pinTitle")}>
        {PIN_GRID.map((row, rowIndex) =>
          row.map((position, columnIndex) => (
            <button
              key={position}
              type="button"
              className="trezor-pin-cell"
              data-testid={`trezor-pin-${rowIndex + 1}-${columnIndex + 1}`}
              data-autofocus={(rowIndex === 0 && columnIndex === 0) || undefined}
              aria-label={t("onboarding.hardware.prompt.cell", { row: rowIndex + 1, column: columnIndex + 1 })}
              disabled={count >= PIN_MAX}
              onClick={() => press(position)}
            />
          )),
        )}
      </div>
      <div className="sheet-actions">
        <DashButton variant="tintedGray" data-testid="trezor-prompt-cancel" onClick={onCancel}>
          {t("common.cancel")}
        </DashButton>
        <DashButton type="submit" variant="filledBlue" data-testid="trezor-pin-submit" disabled={count === 0}>
          {t("onboarding.hardware.prompt.pinSubmit")}
        </DashButton>
      </div>
    </form>
  );
}

const LIVE_PROBLEMS: ReadonlySet<PassphraseProblem> = new Set(["tooLong", "nul"]);

function HiddenWalletForm({ prompt }: { prompt: ShownTrezorPrompt }) {
  const t = useT();
  const id = useId();
  const pair = prompt.kind === "pairPassphrase";
  const field = useRef<HTMLInputElement>(null);
  const repeat = useRef<HTMLInputElement>(null);
  const emptied = useEmptied(undefined, field);
  const repeatEmptied = useEmptied(undefined, repeat);
  const [filled, setFilled] = useState(false);
  const [problem, setProblem] = useState<PassphraseProblem | null>(null);
  const wipe = () => {
    if (field.current) field.current.value = "";
    if (repeat.current) repeat.current.value = "";
    setFilled(false);
  };
  const edit = () => {
    const text = field.current?.value ?? "";
    setFilled(text !== "");
    const found = passphraseProblem(text);
    setProblem(found === "empty" ? null : found);
  };
  const leave = (answer: string | null, confirmation: string | null = null) => {
    wipe();
    answerTrezorPrompt(prompt, answer, confirmation);
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    const result = hiddenWalletAnswer(field.current?.value ?? "", pair ? (repeat.current?.value ?? "") : null);
    if ("problem" in result) {
      if (!LIVE_PROBLEMS.has(result.problem)) wipe();
      setProblem(result.problem);
      field.current?.focus();
      return;
    }
    leave(result.answer, result.confirmation);
  };
  const blocked = !filled || (problem !== null && LIVE_PROBLEMS.has(problem));
  return (
    <form className="secret-form" data-testid="trezor-passphrase" data-kind={prompt.kind} onSubmit={submit} autoComplete="off">
      <CaptureGuard />
      <p className="sheet-text">{t(pair ? "onboarding.hardware.prompt.pairText" : "onboarding.hardware.prompt.passphraseText")}</p>
      <p className="sheet-warning" role="note" data-testid="trezor-passphrase-trust">
        {t("onboarding.hardware.prompt.trust")}
      </p>
      <DashButton variant="tintedBlue" fill data-testid="trezor-passphrase-standard" disabled={filled} onClick={() => leave("")}>
        {t("onboarding.hardware.prompt.standard")}
      </DashButton>
      <div className="form-field">
        <label htmlFor={`${id}-field`}>{t("onboarding.hardware.prompt.field")}</label>
        <input
          ref={emptied}
          id={`${id}-field`}
          type="password"
          autoComplete="off"
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          data-testid="trezor-passphrase-field"
          data-autofocus
          aria-invalid={problem ? true : undefined}
          aria-describedby={`${id}-hint ${id}-problem`}
          onChange={edit}
        />
      </div>
      {pair && (
        <div className="form-field">
          <label htmlFor={`${id}-repeat`}>{t("onboarding.hardware.prompt.repeat")}</label>
          <input
            ref={repeatEmptied}
            id={`${id}-repeat`}
            type="password"
            autoComplete="off"
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            data-testid="trezor-passphrase-repeat"
            aria-invalid={problem === "mismatch" || undefined}
          />
        </div>
      )}
      <p id={`${id}-hint`} className="form-hint">
        {t("onboarding.hardware.prompt.hint")}
      </p>
      <p id={`${id}-problem`} className="form-problem" role="alert" data-testid="trezor-passphrase-error">
        {problem && t(`onboarding.hardware.prompt.problems.${problem}`)}
      </p>
      <p className="form-hint">{t("onboarding.hardware.prompt.recovery")}</p>
      <div className="sheet-actions">
        <DashButton variant="tintedGray" data-testid="trezor-prompt-cancel" onClick={() => leave(null)}>
          {t("common.cancel")}
        </DashButton>
        <DashButton type="submit" variant="filledBlue" data-testid="trezor-passphrase-submit" disabled={blocked}>
          {t("onboarding.hardware.prompt.submit")}
        </DashButton>
      </div>
    </form>
  );
}
