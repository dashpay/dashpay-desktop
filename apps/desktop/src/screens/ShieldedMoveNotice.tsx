// A move out of Shielded of several transitions that Home names (transfer/moveFinish.ts): what moved
// and what is still in Shielded, with Finish where only the user can finish it, and × to leave it (the
// move stops; what is left stays in Shielded). A phone shows each as a notice row; a window as a line of
// the transfers card. Figures brief.

import type { ReactNode } from "react";
import type { NetworkInfo } from "../api/generated/types";
import { creditsToDuffs } from "../api/pending";
import { useCompact } from "../app/layout";
import { Chip, DashButton } from "../components/basics";
import { AddressLine } from "../components/AddressLine";
import { VectorIcon } from "../components/icons/vector";
import { t, useT } from "../i18n";
import { useModel } from "../onboarding/model";
import { SHIELDED_COPY as S, type ShieldedFlow } from "../shielded/flow";
import type { MoveFinisher, MoveLine } from "../transfer/moveFinish";
import { focusIsLost } from "../components/sheet";
import { useDisplay } from "../format/display";
import { NoticeRow, useNoticeAmount } from "./HomeNotice";
import { focusHomeAfterDismiss } from "./ProtocolAdvisoryBanner";

/** The line's words: what is still in Shielded once part moved, or what is pending when nothing moved
 * yet; its amount as the balances write it (`useNoticeAmount`). */
function useMoveLineText(network: NetworkInfo): (m: MoveLine) => ReactNode {
  const tr = useT();
  const amountOf = useNoticeAmount(network);
  return (m) => {
    if (m.kind === "unreadable") return tr("transfer.shielded.error.unreadable");
    const left = amountOf(creditsToDuffs(m.left));
    return BigInt(m.moved) > 0n ? tr.rich("transfer.shielded.move.left", { left }) : tr.rich("home.core.pending", { amount: left });
  };
}

/** After a × that stopped the line at `at` (its row gone, focus with it): the next move's ×, else Home's
 * own place for focus after a dismissed notice. A × that failed keeps its focus. */
async function focusAfterDismiss(at: number) {
  await new Promise((resolve) => requestAnimationFrame(resolve));
  if (!focusIsLost()) return;
  const xs = [...document.querySelectorAll<HTMLElement>('[data-testid^="shielded-move-"][data-testid$="-dismiss"]')];
  const next = xs[at] ?? xs[at - 1];
  if (next) next.focus();
  else focusHomeAfterDismiss();
}

/** Lines that name where the rest goes: those a finish may still run, and the wallet's keys can. */
const NAMES_TO = new Set<MoveLine["kind"]>(["needsUser", "stalled"]);

export function ShieldedMoveNotices({ mover, flow, network, keyless }: { mover: MoveFinisher; flow: ShieldedFlow; network: NetworkInfo; keyless: boolean }) {
  const tr = useT();
  useModel(mover);
  useModel(flow);
  const compact = useCompact();
  const lineText = useMoveLineText(network);
  const display = useDisplay(network);
  // A Finish's PIN step names the move by what its grant caps; where it goes is the step's own
  // line, the address whole.
  mover.describe = (m) => ({ head: tr("components.pinStep.action.move", { amount: display.withUnit(creditsToDuffs(m.remainingCredits)) }), tail: "" });
  const lines = mover.lines.filter((l) => l.kind !== "stopped" || BigInt(l.moved) > 0n);
  if (lines.length === 0) return null;
  const busy = flow.running || flow.quietRunning || mover.busy;
  const why = keyless ? tr("home.keysFirst") : null;
  const finish = (m: MoveLine) => (m.kind === "needsUser" ? () => void mover.byUser(m.id) : undefined);
  const dismiss = (m: MoveLine) => () => {
    const at = lines.findIndex((l) => l.id === m.id);
    void mover.dismiss(m.id).then(() => focusAfterDismiss(at));
  };
  const xOff = (m: MoveLine) => busy && m.kind !== "stopped";
  const icon = (m: MoveLine) => (m.kind === "stopped" || m.kind === "unreadable" ? "warning" : "clock");
  const to = (m: MoveLine) =>
    NAMES_TO.has(m.kind) && !keyless && m.address ? (
      <span className="address-to">
        {m.syncing && (
          <span className="address-to-state" data-testid={`shielded-move-${m.kind}-syncing`}>
            <Chip>{tr("shell.status.syncing")}</Chip>
          </span>
        )}
        {tr.rich("transfer.shielded.move.to", { address: <AddressLine address={m.address} testId={`shielded-move-${m.kind}-to`} /> })}
      </span>
    ) : undefined;
  if (compact)
    return (
      <>
        {lines.map((m) => {
          // Finish may sign at once: its own button, as in a window; the row itself runs nothing.
          const run = finish(m);
          return (
            <NoticeRow
              key={m.id}
              testId={`shielded-move-${m.kind}`}
              icon={icon(m)}
              tone={icon(m) === "warning" ? "reward" : "accent"}
              title={lineText(m)}
              titleTestId={`shielded-move-${m.kind}-text`}
              caption={m.kind === "waiting" ? S.unrecorded.title : to(m)}
              action={run && { label: S.card.finish, testId: `shielded-move-${m.kind}-action`, run, disabled: busy || keyless, why }}
              onDismiss={dismiss(m)}
              dismissTestId={`shielded-move-${m.kind}-dismiss`}
              dismissOff={xOff(m)}
            />
          );
        })}
      </>
    );
  return (
    <section className="platform-card card-l1 transfer-attention" data-testid="shielded-move-notices">
      {lines.map((m) => {
        const run = finish(m);
        return (
          <p key={m.id} className="platform-card-text transfer-attention-line" data-testid={`shielded-move-${m.kind}`} role="status">
            <span className="transfer-attention-text">
              {lineText(m)}
              {m.kind === "waiting" && ` ${S.unrecorded.title}.`}
              {to(m)}
            </span>
            {run && (
              <DashButton variant="tintedBlue" size="small" data-testid={`shielded-move-${m.kind}-action`} disabled={busy || keyless} why={why} onClick={run}>
                {S.card.finish}
              </DashButton>
            )}
            <button
              type="button"
              className="transfer-attention-dismiss"
              data-testid={`shielded-move-${m.kind}-dismiss`}
              aria-label={t("components.toast.dismiss")}
              aria-disabled={xOff(m) || undefined}
              onClick={xOff(m) ? undefined : dismiss(m)}
            >
              <VectorIcon name="close" size={16} />
            </button>
          </p>
        );
      })}
    </section>
  );
}
