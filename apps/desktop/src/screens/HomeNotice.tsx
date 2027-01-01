// Home's notices on a phone: one row for every notice, the DashPay offer's build. An icon disc, a
// one-line title, an optional one-line caption, then a chevron when the row opens something, or a
// button for an action that may sign or send, and × when it can be put away. What a notice has to say
// beyond its title is in the sheet it opens.

import { useId, useLayoutEffect, useRef, useState, type MouseEvent, type ReactNode, type RefObject } from "react";
import type { NetworkInfo } from "../api/generated/types";
import { useUi } from "../app/ui";
import { AmountText, DashButton, drawsGlyph } from "../components/basics";
import { VectorBadge, VectorIcon, type VectorName, type VectorTone } from "../components/icons/vector";
import { Leaving, useLeavingRows, type LeavingProps } from "../components/leavingRows";
import { Sheet } from "../components/sheet";
import { useDisplay } from "../format/display";
import { useT } from "../i18n";

/** Lines `title` takes at `width` px, and whether something in it is wider than that and would be broken or cut (an
 * amount and its unit, a long word): a copy laid out off screen, so the row's own layout never moves. */
function fitAt(title: HTMLElement, width: number): { lines: number; overflows: boolean } {
  const copy = title.cloneNode(true) as HTMLElement;
  copy.dataset.measure = "";
  copy.style.cssText = `position:absolute;visibility:hidden;left:-9999px;top:0;display:block;width:${width}px;-webkit-line-clamp:none;line-clamp:none;overflow:visible;overflow-wrap:normal;word-break:normal`;
  title.parentElement!.appendChild(copy);
  const lines = Math.round(copy.getBoundingClientRect().height / Number.parseFloat(getComputedStyle(copy).lineHeight));
  const overflows = copy.scrollWidth > width + 0.5;
  copy.remove();
  return { lines, overflows };
}

/** Whether a row's button goes under its title: when beside the button the title would take more than
 * two lines, or would not fit at all (an amount in a long unit never wraps). From the row's width, the button's and the title's words alone, never from which way it
 * is drawn now, so it settles at once and doesn't move between states. Decided again when the row's
 * size, its title or its button's label changes, and set on the element at once, so the frame that
 * shows the change already has it. */
function useStacked(open: RefObject<HTMLDivElement | null>, on: boolean): boolean {
  const [stacked, setStacked] = useState(false);
  useLayoutEffect(() => {
    const el = open.current;
    if (!on || !el) return;
    const decide = () => {
      const title = el.querySelector<HTMLElement>(".home-join-title");
      const button = el.querySelector<HTMLElement>(".home-notice-action");
      const disc = el.firstElementChild as HTMLElement | null;
      if (!title || !button || !disc) return;
      const style = getComputedStyle(el);
      const inner = el.clientWidth - Number.parseFloat(style.paddingLeft) - Number.parseFloat(style.paddingRight);
      const gap = Number.parseFloat(style.columnGap) || 0;
      const beside = inner - disc.getBoundingClientRect().width - button.getBoundingClientRect().width - 2 * gap;
      const fit = fitAt(title, beside);
      const now = fit.lines > 2 || fit.overflows;
      el.toggleAttribute("data-stacked", now);
      setStacked(now);
    };
    decide();
    const sizes = new ResizeObserver(decide);
    sizes.observe(el);
    const title = el.querySelector(".home-join-title");
    if (title) sizes.observe(title);
    // Words that change (an amount, a label) without changing the row's size; not the measuring copy.
    const measuring = (n: Node) => n instanceof HTMLElement && "measure" in n.dataset;
    const words = new MutationObserver((records) => {
      if (records.every((r) => [...r.addedNodes, ...r.removedNodes].some(measuring))) return;
      decide();
    });
    words.observe(el, { childList: true, characterData: true, subtree: true });
    return () => {
      sizes.disconnect();
      words.disconnect();
    };
  }, [open, on]);
  return on && stacked;
}

/** An amount in a notice's title, as the balances write it: its figure, short, and
 * the Dash mark, or the unit's name for a unit smaller than a Dash. */
export function useNoticeAmount(network: NetworkInfo): (duffs: number) => ReactNode {
  const shown = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  return (duffs) => (discreet ? shown.masked() : <AmountText text={shown.brief(duffs)} unitName={shown.name} glyph={drawsGlyph(shown.name)} />);
}

export type NoticeRowProps = {
  testId: string;
  icon: VectorName;
  tone: VectorTone;
  title: ReactNode;
  titleTestId?: string;
  caption?: ReactNode;
  /** The caption takes the lines it needs, where nothing else would say the rest of it. */
  captionWraps?: boolean;
  /** What the row opens: an action, or a sheet holding `details`. */
  onOpen?: () => void;
  openTestId?: string;
  /** The sheet the row opens, when it opens no action of its own. */
  details?: { title: string; testId: string; body: (close: () => void) => ReactNode; onClose?: () => void };
  /** An action that may sign or send at once: its own button, and the row itself opens nothing. While it
   * is off, why is said on the row's second line, in the caption's place. */
  action?: { label: string; testId: string; run: () => void; busy?: boolean; disabled?: boolean; why?: string | null };
  onDismiss?: (event: MouseEvent<HTMLButtonElement>) => void;
  dismissTestId?: string;
  dismissLabel?: string;
  dismissDisabled?: boolean;
  /** The × is off for now but keeps a keyboard user's focus (`aria-disabled`), rather than `dismissDisabled`. */
  dismissOff?: boolean;
  /** A failure to show under the row (a dismissal that did not go through). */
  problem?: string | null;
  problemTestId?: string;
  /** One of Home's transfer lines (TransferAttention's), as a window's card holds them: `data-transfer-attention`. */
  transferAttention?: boolean;
  /** Its root's part in a collapse (`LeavingNotices`). */
  leave?: LeavingProps;
};

export function NoticeRow({ testId, icon, tone, title, titleTestId, caption, captionWraps, onOpen, openTestId, details, action, onDismiss, dismissTestId, dismissLabel, dismissDisabled, dismissOff, problem, problemTestId, transferAttention, leave }: NoticeRowProps) {
  const tr = useT();
  const [open, setOpen] = useState(false);
  const titleId = useId();
  const captionId = useId();
  const whyId = useId();
  const why = action?.disabled ? (action.why ?? null) : null;
  const openRef = useRef<HTMLDivElement>(null);
  const stacked = useStacked(openRef, !!action);
  const opens = onOpen ?? (details ? () => setOpen(true) : undefined);
  const body = (
    <>
      <VectorBadge name={icon} look="tint" tone={tone} size={32} />
      <span className="home-notice-text">
        <span className="home-join-title" data-testid={titleTestId} id={titleId}>
          {title}
        </span>
        {why ? (
          <span className="home-notice-caption home-notice-why" id={whyId}>
            {why}
          </span>
        ) : (
          caption && (
            <span className={captionWraps ? "home-notice-caption home-notice-wraps" : "home-notice-caption"} id={captionId}>
              {caption}
            </span>
          )
        )}
      </span>
      {opens && <VectorIcon name="chevronRight" size={18} className="home-join-chevron" />}
      {action && (
        // Its row says what it acts on (the title, then where it goes or why it is off), as the row did
        // when it was the press itself: several rows' buttons share one label.
        <DashButton
          variant="tintedBlue"
          size="small"
          className="home-notice-action asks-network"
          data-testid={action.testId}
          busy={action.busy}
          disabled={action.disabled}
          why={why}
          whyId={why ? `${titleId} ${whyId}` : undefined}
          aria-describedby={caption ? `${titleId} ${captionId}` : titleId}
          onClick={action.run}
        >
          <span>{action.label}</span>
        </DashButton>
      )}
    </>
  );
  return (
    <section className="home-join-row home-notice card-l1" data-testid={testId} data-transfer-attention={transferAttention || undefined} {...leave}>
      {/* Announced once, the title only: a button's contents are not announced as a region. */}
      <span className="sr-only" role="status">
        {title}
      </span>
      {opens ? (
        <button type="button" className="home-join-open" data-testid={openTestId} aria-labelledby={titleId} aria-haspopup={details && !onOpen ? "dialog" : undefined} onClick={opens}>
          {body}
        </button>
      ) : (
        <div className="home-join-open" ref={openRef} data-stacked={stacked || undefined}>
          {body}
        </div>
      )}
      {onDismiss && (
        <button type="button" className="home-join-dismiss" data-testid={dismissTestId} aria-label={dismissLabel ?? tr("components.toast.dismiss")} aria-describedby={titleId} disabled={dismissDisabled} aria-disabled={dismissOff || undefined} onClick={dismissOff ? undefined : onDismiss}>
          <VectorIcon name="close" size={16} />
        </button>
      )}
      {problem && (
        <p className="field-error home-notice-problem" role="alert" data-testid={problemTestId}>
          {problem}
        </p>
      )}
      {open && details && (
        <Sheet
          title={details.title}
          width="small"
          testId={details.testId}
          onClose={() => {
            setOpen(false);
            details.onClose?.();
          }}
        >
          {details.body(() => setOpen(false))}
        </Sheet>
      )}
    </section>
  );
}

/** Notices the user can put away: one whose removal was marked (`markRemoved(list, key)`) collapses where it
 * was once it goes, on a phone (components/leavingRows.tsx); one gone any other way goes at once. `children`
 * draws a notice from its row, giving its root the collapse's props. */
export function LeavingNotices<T>({ list, rows, keyOf, when, children }: { list: string; rows: readonly T[]; keyOf: (row: T) => string; when?: (row: T) => boolean; children: (row: T, leave: LeavingProps, gone: () => void) => ReactNode }) {
  const leaving = useLeavingRows(list, rows, keyOf, { when });
  return leaving.shown.map(({ row, key, leaving: going }) => (
    <Leaving key={key} leaving={going} onGone={() => leaving.done(key)}>
      {(leave) => children(row, leave, () => leaving.done(key))}
    </Leaving>
  ));
}

/** Whether this notice going would bring back Home's join offer, which hides while any notice stands
 * (compact-design.css): it is the last notice standing and the offer is drawn, on a screen tall enough to show
 * it. Then the offer takes its place at once, rather than coming in under the notice's collapse. */
export function offerWaits(): boolean {
  const tray = document.querySelector('[data-testid="home-notices"]');
  if (!tray || window.matchMedia("(max-height: 720px)").matches) return false;
  const standing = [...tray.children].filter((notice) => !notice.hasAttribute("data-collapsing"));
  return standing.length <= 1 && document.querySelector(".page-overview .home-join-row:not(.phrase-backup, .home-notice, [data-collapsing])") !== null;
}
