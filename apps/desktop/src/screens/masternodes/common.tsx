// Pieces the Governance screens share (MG-09): the clock that re-reads times, status chips, the
// weighted vote bar and a More button's menu.

import { useEffect, useRef, useState, type ReactNode } from "react";
import type { VoteTally } from "../../api/generated/types";
import { useCompact } from "../../app/layout";
import { Dropdown } from "../../components/Dropdown";
import { GovText, voteBar, type ChipView, type NodeNames } from "../../governance/model";
import { nodeNameParts } from "../../governance/nodeName";
import { useT } from "../../i18n";

const TICK_MS = 30_000;

/** Seconds since the epoch, re-read every 30 s: the clock card's "left" counts down with it. */
export function useNowSecs(): number {
  const [now, setNow] = useState(() => Math.floor(Date.now() / 1000));
  useEffect(() => {
    const t = setInterval(() => setNow(Math.floor(Date.now() / 1000)), TICK_MS);
    return () => clearInterval(t);
  }, []);
  return now;
}

/** How long after a wizard step appears a repeat click (`detail` > 1) on its Continue is taken as
 * the tail of the click that opened it. */
const REPEAT_CLICK_MS = 1000;

/** A wizard's Continue, Back or Cancel: the second click of a double click lands on the button now
 * under the pointer on the step it opened, so a repeat click soon after the step appeared is
 * dropped (prevented, and `true` returned for a button that acts in its handler). Single clicks and
 * Enter (`detail` 0) always count, and so does a repeat click on a step that was already showing. */
export function useOneStepPerClick(step: string) {
  const shownAt = useRef(0);
  useEffect(() => {
    shownAt.current = performance.now();
  }, [step]);
  return (e: { detail: number; preventDefault: () => void }): boolean => {
    const dropped = e.detail > 1 && performance.now() - shownAt.current < REPEAT_CLICK_MS;
    if (dropped) e.preventDefault();
    return dropped;
  };
}

export function StatusChip({ chip, testId }: { chip: ChipView; testId?: string }) {
  useT();
  return (
    <span className={`chip chip-${chip.tone} mg-status`} title={chip.tooltip || undefined} data-testid={testId}>
      {chip.text}
    </span>
  );
}

/** Yes / no / abstain by weight with the funding line; the text beside it says the same. */
export function VoteBar({ tally, threshold, weight }: { tally: VoteTally; threshold: number; weight: number }) {
  const b = voteBar(tally, threshold, weight);
  return (
    <span className="mg-votebar" aria-hidden="true">
      <span className="mg-vote-yes" style={{ width: `${b.yes}%` }} />
      <span className="mg-vote-no" style={{ width: `${b.no}%` }} />
      <span className="mg-vote-abstain" style={{ width: `${b.abstain}%` }} />
      <span className="mg-threshold" style={{ left: `${b.line}%` }} />
    </span>
  );
}

export interface MenuItem {
  id: string;
  title: string;
  onSelect: () => void;
  disabled?: boolean;
  /** Listed only in the compact layout: an action the page header shows as its own button in a
   * window folds in here on a phone. */
  compactOnly?: boolean;
}

/** "More": a menu button whose items close it; Escape and a click elsewhere close it too. The shared
 * dropdown draws it, raised over the page and never pushing it. */
export function MoreMenu({ items, testId }: { items: MenuItem[]; testId: string }) {
  useT();
  const compact = useCompact();
  const [open, setOpen] = useState(false);
  const shown = items.filter((item) => compact || !item.compactOnly);
  return (
    <Dropdown<string | null>
      role="menu"
      open={open}
      onOpenChange={setOpen}
      value={null}
      options={shown.map((item) => ({ value: item.id, text: item.title, content: item.title, testId: `${testId}-${item.id}`, disabled: item.disabled }))}
      onPick={(id) => shown.find((item) => item.id === id)?.onSelect()}
      label={GovText.more}
      trigger={GovText.more}
      triggerProps={{ className: "dash-button dash-button-tintedGray dash-button-small", "data-testid": testId }}
      align="end"
      className="mg-menu-anchor"
    />
  );
}

/** An info or warning notice with an optional action at its end. */
export function Notice({ tone, testId, children, action, id }: { tone: "info" | "warning"; testId: string; children: ReactNode; action?: ReactNode; id?: string }) {
  return (
    <div id={id} className={`mg-notice mg-notice-${tone} ${action ? "mg-notice-row" : ""}`} role={tone === "info" ? undefined : "status"} data-testid={testId}>
      <span>{children}</span>
      {action}
    </div>
  );
}

/** A voting row's class: a row whose masternode has a service is marked, so its name may wrap and its service stays
 * whole (app.css); a row without one is left as it was. */
export const voterRowClass = (node: Parameters<typeof nodeNameParts>[0], names?: NodeNames) =>
  nodeNameParts(node, names).service ? "mg-roles-pair mg-voter-row-service" : "mg-roles-pair";

/** A voting row's masternode: its name wraps where it must, its service (an IPv6 address and port, say) stays whole. */
export function NodeName({ node, names }: { node: Parameters<typeof nodeNameParts>[0]; names?: NodeNames }) {
  const t = useT();
  const { name, service } = nodeNameParts(node, names);
  if (!service) return <span className="mg-voter-name">{name}</span>;
  return <>{t.rich("masternodes.governance.withService", { name: <span className="mg-voter-name">{name}</span>, service: <span className="mg-voter-service">{service}</span> })}</>;
}
