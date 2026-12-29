// The network choice (network/choice.ts): a segmented Mainnet / Testnet control, shown at
// onboarding's first run and in Settings ▸ General. `useNetworkPicker` holds the choice and the
// switch (network/switch.ts): a network with a wallet asks first, once it knows whether a wallet
// has a transfer or a lock to finish; the switch then runs behind the window's switching card
// (`SwitchingCard`, above every page) and the page boots again on the new network. The control,
// the notes under it and the question are `NetworkPicker`.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState } from "react";
import type { ChosenNetwork, NetworkChoiceView } from "../api/generated/types";
import { keys, useBackend, useLockStatus, useNetworkChoice, useWallets } from "../api/queries";
import { ui, useUi } from "../app/ui";
import { NETWORK_CHOICES, networkName, NetworkText } from "../network/choice";
import { bootAgain, hasPendingLocks, switchOutcome, trackNetworkSwitch } from "../network/switch";
import { useT } from "../i18n";
import { ChoiceOnPhone } from "./adaptive";
import { DashButton } from "./basics";
import { Sheet } from "./sheet";

const chosenOf = (kind: string): ChosenNetwork | null => (kind === "mainnet" || kind === "testnet" ? kind : null);

/** The segment that describes the network currently shown by the window. */
export function selectedNetwork(view: Pick<NetworkChoiceView, "active">): ChosenNetwork | null {
  return chosenOf(view.active.kind);
}

/** The network the next start uses, when this pinned window's differs from the saved choice. */
export function nextStartNetwork(view: Pick<NetworkChoiceView, "active" | "chosen" | "forcedByFlag">): ChosenNetwork | null {
  return view.forcedByFlag && view.chosen !== selectedNetwork(view) ? view.chosen : null;
}

export function useNetworkPicker(onFailed?: () => void) {
  const backend = useBackend();
  const client = useQueryClient();
  const query = useNetworkChoice();
  // A first run (issue 1867): no network is open until this choice opens one.
  const firstRun = query.data?.firstRun === true;
  const wallets = useWallets(!firstRun);
  const lock = useLockStatus(!firstRun);
  const [confirming, setConfirming] = useState<ChosenNetwork | null>(null);
  // Each question reads afresh: one asked again does not go by the answer to the last.
  const [attempt, setAttempt] = useState(0);
  const [problem, setProblem] = useState<string | null>(null);
  // The network the window is moving to, until the page boots again (or a refusal ends it).
  const switching = useUi((s) => s.switching);
  const view = query.data ?? null;
  const pinned = view?.forcedByFlag ?? false;
  // The segment shown pressed is always the network this window runs, none before a first run's
  // choice; a pinned window says what the next start opens.
  const current = view && !firstRun ? selectedNetwork(view) : null;
  const nextStart = view ? nextStartNetwork(view) : null;
  const walletIds = wallets.data?.map((w) => w.walletId) ?? [];
  // Asks unless the network is known to have no wallet (the list may still be loading, or failed).
  const noWallet = firstRun || (wallets.isSuccess && walletIds.length === 0);
  // While the question is up: whether a wallet has a transfer or a lock to finish, read for this
  // question, and again when the wallet list arrives or changes. A list or a read that failed
  // counts as one.
  const pendingLocks = useQuery({
    queryKey: ["networkSwitchPending", attempt, walletIds],
    queryFn: () => hasPendingLocks(backend, walletIds),
    enabled: confirming !== null && wallets.isSuccess,
    gcTime: 0,
    staleTime: 0,
  });
  const checking = confirming !== null && (wallets.isPending || (wallets.isSuccess && pendingLocks.isPending));
  const pending = !checking && (wallets.isError || pendingLocks.isError || pendingLocks.data === true);
  const run = useMutation({
    mutationFn: (to: ChosenNetwork) => trackNetworkSwitch(backend.switchNetwork(to)),
    onMutate: (to) => {
      setProblem(null);
      ui.set({ switching: to });
    },
    onSuccess: (result, to) => {
      if (result.opened !== null) return void bootAgain(result.choice.saved && result.choice.chosen === to ? null : NetworkText.notSaved);
      // Pinned: saved for the next start, and the window stays.
      ui.set({ switching: null });
      client.setQueryData(keys.networkChoice, result.choice);
    },
    onError: (e, to) => {
      onFailed?.();
      const outcome = switchOutcome(e, to, current ?? to, lock.data?.encrypted === true);
      // A first run had nothing open, and still has not: it says so where the choice is.
      if ("reboot" in outcome && firstRun) {
        ui.set({ switching: null });
        return setProblem(NetworkText.notSwitched);
      }
      if ("reboot" in outcome) return void bootAgain(outcome.reboot);
      if ("recovery" in outcome) return void ui.set({ switching: null, switchRefusal: { network: to, refusal: outcome.recovery } });
      ui.set({ switching: null });
      setProblem(outcome.problem);
    },
  });
  const choose = (to: ChosenNetwork): boolean => {
    if (ui.get().switching) return false;
    // A pinned window cannot switch, but the next start's choice can still be saved.
    if (pinned) {
      if (to === view?.chosen) return false;
      ui.set({ switching: to });
      run.mutate(to);
      return true;
    }
    if (firstRun) {
      ui.set({ switching: to });
      run.mutate(to);
      return true;
    }
    if (to === current) return false;
    if (noWallet) {
      ui.set({ switching: to });
      run.mutate(to);
      return true;
    }
    setAttempt((n) => n + 1);
    setConfirming(to);
    return false;
  };
  return {
    /** The network the control shows pressed; `null` while it is read, or when dw-app has no such command. */
    choice: current,
    /** The network this window runs, regtest and devnet too. */
    running: view && !firstRun ? view.active.kind : null,
    /** The network of the two this window is on, a first run's included; `null` on another or while it is read. */
    window: view ? selectedNetwork(view) : null,
    /** No network choice is saved yet: a wallet waits for it. */
    firstRun,
    available: view !== null,
    loading: query.isPending,
    /** The network the window is moving to, behind the switching card. */
    switching,
    /** The question before a switch: where to, whether it is still checking for unfinished
     * transfers (Switch waits), and whether there are some (or it could not tell). */
    confirming: confirming && { to: confirming, checking, pending },
    /** The window was started with `--network` (or a flag of one network): it only saves the choice. */
    pinned: view?.forcedByFlag ? view.active.kind : null,
    nextStart,
    problem,
    choose,
    confirm: () => {
      if (!confirming || checking || ui.get().switching) return;
      const to = confirming;
      setConfirming(null);
      ui.set({ switching: to });
      run.mutate(to);
    },
    cancel: () => setConfirming(null),
  };
}

/** The card a network switch runs behind, above every page and onboarding: it stays until the
 * page boots again, or the switch is refused. */
export function SwitchingCard() {
  const switching = useUi((s) => s.switching);
  if (!switching) return null;
  return (
    <Sheet title={NetworkText.opening(switching)} width="small" testId="network-switching" closable={false} onClose={() => undefined}>
      <p className="sheet-text network-switching" role="status" aria-busy="true" aria-label={NetworkText.opening(switching)}>
        <span className="spinner" aria-hidden="true" />
      </p>
    </Sheet>
  );
}

export type NetworkPickerState = ReturnType<typeof useNetworkPicker>;

/** `row`: a phone's settings list shows it as a row that opens the choices in a sheet.
 * `assumed`: before a first run's choice, the default network Welcome opens on action, shown
 * pressed; choosing it does nothing more than those buttons do. */
export function NetworkPicker({
  state,
  testId,
  row = false,
  assumed,
  showProblem = true,
}: {
  state: NetworkPickerState;
  testId: string;
  row?: boolean;
  assumed?: ChosenNetwork;
  showProblem?: boolean;
}) {
  const t = useT();
  const id = useId();
  const { choice, available, loading, switching, confirming } = state;
  const shown = choice ?? (state.firstRun ? (assumed ?? null) : null);
  const control = (
    <div className="settings-row">
      <span className="settings-row-title" id={`${id}-label`}>
        {NetworkText.title}
      </span>
      {/* A radio group with its title, each choice by its name: what a screen reader lists. */}
      <div className="segmented" role="radiogroup" aria-labelledby={`${id}-label`}>
        {NETWORK_CHOICES.map((c) => (
          <button
            key={c.choice}
            type="button"
            role="radio"
            className="segment"
            data-testid={`${testId}-${c.choice}`}
            aria-checked={shown === c.choice}
            disabled={!available || switching !== null}
            onClick={() => (choice === null && shown === c.choice ? undefined : state.choose(c.choice))}
          >
            {c.label}
          </button>
        ))}
      </div>
    </div>
  );
  return (
    <div className="network-picker" data-testid={testId}>
      {row ? (
        <ChoiceOnPhone
          title={NetworkText.title}
          choices={NETWORK_CHOICES.map((c) => ({ value: c.choice, label: c.label, testId: `${testId}-${c.choice}` }))}
          current={choice}
          onPick={(c) => c && state.choose(c)}
          value={choice === null ? (state.running ? networkName(state.running) : "") : undefined}
          disabled={!available || switching !== null}
          icon="globe"
          tone="green"
          testId={`${testId}-row`}
        >
          {control}
        </ChoiceOnPhone>
      ) : (
        control
      )}
      {!loading && !available && (
        <p className="field-hint settings-hint" data-testid={`${testId}-unavailable`}>
          {NetworkText.unavailable}
        </p>
      )}
      {state.pinned && (
        <p className="field-hint settings-hint" data-testid={`${testId}-pinned`}>
          {NetworkText.pinned(state.pinned, state.nextStart)}
        </p>
      )}
      {showProblem && state.problem && (
        <p className="form-problem" role="alert" data-testid={`${testId}-problem`}>
          {state.problem}
        </p>
      )}
      {confirming && choice && (
        <Sheet title={NetworkText.confirmTitle(confirming.to)} width="small" testId="network-switch-sheet" onClose={state.cancel}>
          <p className="sheet-text">{NetworkText.confirmText(confirming.to, choice)}</p>
          {confirming.checking && (
            <p className="sheet-text" role="status" data-testid="network-switch-checking">
              {NetworkText.checking}
            </p>
          )}
          {confirming.pending && (
            <p className="sheet-text" data-testid="network-switch-pending">
              {NetworkText.confirmPending(choice)}
            </p>
          )}
          <div className="sheet-actions">
            <DashButton variant="tintedGray" data-autofocus onClick={state.cancel}>
              {t("common.cancel")}
            </DashButton>
            <DashButton variant="filledBlue" data-testid="network-switch-confirm" disabled={confirming.checking} onClick={state.confirm}>
              {NetworkText.confirm}
            </DashButton>
          </div>
        </Sheet>
      )}
    </div>
  );
}
