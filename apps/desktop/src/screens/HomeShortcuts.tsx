// Home's shortcut bar and its editor (app/shortcuts.ts). The bar holds four of the wallet's
// destinations; its Edit button, a long press on a phone, or a right click on a computer opens the
// editor, where a slot is picked and then what goes in it. Each change is saved at once.

import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import type { NetworkInfo } from "../api/generated/types";
import { useBackend, useDashPayShell, useLockStatus, useWallets } from "../api/queries";
import { useLaunch } from "../app/App";
import { useCoinJoinAsked } from "../app/coinJoinAsked";
import { device } from "../app/device";
import { layoutClass, useCompact } from "../app/layout";
import { fileBackedUp } from "../app/backupReminder";
import { phraseNotBackedUp, usePhraseBackups } from "../app/phraseBackup";
import { navigate, openActivity, openExplore, openPayForm, openScanner, ui, useUi } from "../app/ui";
import { available, backupTileSlot, keepsTile, moveShortcut, moveShortcutTo, placeShortcut, selectedSlot, shownShortcuts, withShortcuts, type ShortcutContext, type ShortcutId } from "../app/shortcuts";
import { usePhraseOnly } from "../app/useDeviceUnlock";
import { useVaultLockGuard } from "../app/vaultLockGuard";
import { useTitleFit } from "../components/adaptive";
import { DashButton, GlyphIcon, Icon, VisuallyHidden } from "../components/basics";
import { VectorIcon, type VectorName } from "../components/icons/vector";
import type { UsedIcon } from "../components/icons";
import { Sheet } from "../components/sheet";
import { sidebarJoins } from "../components/shell";
import { showToast } from "../components/toast";
import { useT, type Translate } from "../i18n";
import { savePrefs } from "../settings/prefs";
import { walletConnectNetworkSupported, walletConnectPlatformSupported } from "../walletconnect/model";
import "./everyday.css";

type Tone = "green" | "blue" | "lightBlue" | "orange" | "gray";
type Look = { icon: UsedIcon } | { vector: VectorName; tone: Tone; glyph: ReactNode };

const LOOKS: Record<ShortcutId, Look> = {
  receive: { icon: "shortcutReceive" },
  send: { icon: "shortcutSend" },
  scan: { icon: "shortcutScanQR" },
  transfer: { icon: "transfer" },
  backup: { icon: "shortcutBackup" },
  payContact: { vector: "payContact", tone: "green", glyph: <path d="M9.5 11a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM4 19c.6-3 2.8-4.5 5.5-4.5S14.4 16 15 19M16 8.5h5m-2-2 2 2-2 2" /> },
  requestAmount: { vector: "request", tone: "green", glyph: <path d="M12 4v11m-4.5-4.5L12 15l4.5-4.5M6 19h12" /> },
  swap: { vector: "swap", tone: "lightBlue", glyph: <path d="M5 8.5h13m-3.5-3.5L18 8.5 14.5 12M19 15.5H6m3.5 3.5L6 15.5 9.5 12" /> },
  stores: { vector: "store", tone: "blue", glyph: <path d="M3.5 9.5h17l-1.7 9.3a1.5 1.5 0 0 1-1.5 1.2H6.7a1.5 1.5 0 0 1-1.5-1.2ZM8.5 9.5l2.5-5.5M15.5 9.5 13 4M9 13.5v3M12 13.5v3M15 13.5v3" /> },
  atms: { vector: "atm", tone: "green", glyph: <path d="M5.5 4h13a2 2 0 0 1 2 2v6.5a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2ZM7 14.5V20h10v-5.5M9.5 9.25h5" /> },
  buyDash: { vector: "buyDash", tone: "lightBlue", glyph: <path d="M5.25 5.5h13.5A2.25 2.25 0 0 1 21 7.75v8.5a2.25 2.25 0 0 1-2.25 2.25H5.25A2.25 2.25 0 0 1 3 16.25v-8.5A2.25 2.25 0 0 1 5.25 5.5ZM3 10h18M6.5 14.75h4" /> },
  coinJoin: { vector: "coinJoin", tone: "blue", glyph: <path d="M7 7.5h7.5a3 3 0 0 1 0 6H9.5a3 3 0 0 0 0 6H17M7 7.5l2.5-2.5M7 7.5 9.5 10M17 19.5 14.5 17M17 19.5 14.5 22" /> },
  shielded: { vector: "security", tone: "blue", glyph: <path d="M12 3.5 5.5 6v5.5c0 4 2.8 7.2 6.5 8.5 3.7-1.3 6.5-4.5 6.5-8.5V6L12 3.5Zm-3 8.5 2.2 2.2L15.5 10" /> },
  walletConnect: { vector: "walletConnect", tone: "lightBlue", glyph: <path d="M6.5 10a7.8 7.8 0 0 1 11 0M4 13l3 3 3-3 2 2 2-2 3 3 3-3" /> },
  activity: { vector: "activity", tone: "lightBlue", glyph: <path d="M5 7h14M5 12h14M5 17h9" /> },
  lock: { vector: "lock", tone: "gray", glyph: <path d="M7 11V8.5a5 5 0 0 1 10 0V11M6 11h12v8.5H6V11Zm6 3.5v2" /> },
};

export function shortcutTitle(t: Translate, id: ShortcutId): string {
  return t(`home.shortcuts.${id}`);
}

/** A window's line glyphs for the four first shortcuts (the desktop's redesign); a phone keeps LOOKS. */
const LINES: Partial<Record<ShortcutId, string>> = {
  receive: "M16 4 4 16m10 0H4V6",
  send: "M4 16 16 4M6 4h10v10",
  transfer: "M3 6h14l-4-4m4 12H3l4 4",
  backup: "M10 2 3 5v4c0 4 3 7 7 9 4-2 7-5 7-9V5L10 2Zm-3 8 2 2 4-5",
};

function ShortcutIcon({ id }: { id: ShortcutId }) {
  const look = LOOKS[id];
  const line = useCompact() ? undefined : LINES[id];
  if (line)
    return (
      <svg className="shortcut-icon" viewBox="0 0 20 20" aria-hidden="true">
        <path d={line} />
      </svg>
    );
  if ("icon" in look) return <Icon id={look.icon} size={46} className="shortcut-icon" />;
  return (
    <GlyphIcon vector={look.vector} size={46} className={`shortcut-icon shortcut-glyph is-${look.tone}`}>
      {look.glyph}
    </GlyphIcon>
  );
}

/** A tile's name. WalletConnect is longer than a narrow phone's tile, and may take a second line between its two words. */
const ShortcutName = ({ name }: { name: string }) => <span className="shortcut-title">{name.replace("WalletConnect", "Wallet\u200bConnect")}</span>;

/** What decides which destinations this wallet has, read the way the shell reads it. */
function useShortcutContext(walletId: string, network: NetworkInfo, shielded: boolean): ShortcutContext {
  const compact = useCompact();
  const walletConnect = useUi((s) => walletConnectPlatformSupported() && walletConnectNetworkSupported(network.kind) && s.prefs.walletConnectNetworks.includes(network.dirName));
  const status = useDashPayShell(walletId).status;
  const lock = useLockStatus();
  const trezor = useWallets().data?.some((w) => w.walletId === walletId && w.trezor) === true;
  const asked = useCoinJoinAsked(walletId);
  const placed = useUi((s) => s.prefs.homeShortcuts?.[walletId]?.includes("coinJoin") === true);
  return {
    compact,
    walletConnect,
    joined: status !== undefined && !sidebarJoins(status),
    canLock: lock.data?.encrypted === true,
    shielded,
    trezor,
    coinJoin: !compact || asked || placed,
  };
}

/** Puts the cursor in Receive's amount once the page shows it. */
function focusRequestAmount(tries = 30) {
  requestAnimationFrame(() => {
    const field = document.querySelector<HTMLInputElement>('[data-testid="request-amount"]');
    if (field) {
      field.scrollIntoView({ block: "center" });
      field.focus();
    } else if (tries > 0) focusRequestAmount(tries - 1);
  });
}

export interface ShortcutActions {
  transfer: () => void;
  shielded: () => void;
}

function useRun(actions: ShortcutActions) {
  const guard = useVaultLockGuard();
  return (id: ShortcutId) => {
    switch (id) {
      case "receive":
        return navigate("receive");
      case "send":
        return openPayForm();
      case "scan":
        return openScanner();
      case "transfer":
        return actions.transfer();
      case "shielded":
        return actions.shielded();
      case "payContact":
        return navigate("contacts");
      case "requestAmount":
        navigate("receive");
        return focusRequestAmount();
      case "swap":
        return navigate("swap");
      case "stores":
        return openExplore("spend");
      case "atms":
        return openExplore("atms");
      case "buyDash":
        return openExplore("buy");
      case "coinJoin":
        return navigate("coinJoin");
      case "backup":
        return navigate("settings", { settingsTab: "backups" });
      case "walletConnect":
        return navigate("walletConnect");
      case "activity":
        return openActivity();
      case "lock":
        return void guard?.lockNow("manual");
    }
  };
}

/** Swallows the click that the finger just lifted may still make, for `ms` at most. It often makes none: a new
 * press ends the wait, so that its own click goes through. */
function swallowReleaseClick(ms: number) {
  const over = new AbortController();
  const options = { capture: true, signal: over.signal };
  const stop = (e: Event) => {
    e.stopPropagation();
    e.preventDefault();
    over.abort();
  };
  document.addEventListener("click", stop, options);
  document.addEventListener("pointerdown", () => over.abort(), options);
  setTimeout(() => over.abort(), ms);
}

/** A press held this long opens the editor (a phone's long press). */
const LONG_PRESS_MS = 500;

/** A held touch (a phone's long press) calls `onLong` with the slot it was on. The click that ends
 * it lands wherever the finger lifts, by then on the editor, so that one click is swallowed. A mouse
 * uses a right click instead. */
function useLongPress(onLong: (slot: number) => void) {
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const fired = useRef(false);
  const start = useRef<{ x: number; y: number } | null>(null);
  const cancel = () => {
    clearTimeout(timer.current);
    start.current = null;
  };
  useEffect(() => () => clearTimeout(timer.current), []);
  return (slot: number) => ({
    onPointerDown: (e: React.PointerEvent) => {
      if (e.pointerType === "mouse") return;
      fired.current = false;
      start.current = { x: e.clientX, y: e.clientY };
      clearTimeout(timer.current);
      timer.current = setTimeout(() => {
        fired.current = true;
        device.haptic("light");
        onLong(slot);
      }, LONG_PRESS_MS);
    },
    onPointerMove: (e: React.PointerEvent) => {
      if (start.current && Math.hypot(e.clientX - start.current.x, e.clientY - start.current.y) > 10) cancel();
    },
    onPointerUp: () => {
      cancel();
      if (fired.current) swallowReleaseClick(600);
      fired.current = false;
    },
    onPointerCancel: cancel,
    onPointerLeave: cancel,
  });
}

function EditGlyph() {
  return (
    <>
      <svg viewBox="0 0 24 24" aria-hidden="true" className="regular-only shortcut-edit-glyph">
        <path d="M5 7h8m4 0h2M5 17h2m4 0h8" />
        <circle cx="15" cy="7" r="2.2" />
        <circle cx="9" cy="17" r="2.2" />
      </svg>
      <VectorIcon name="pencil" size={14} className="compact-only shortcut-edit-pencil" />
    </>
  );
}

/** A phone's Back up tile while the wallet has a backup to make. `phrase`: it holds a recovery phrase that
 * was never backed up (a wallet restored from its phrase has none to back up). `file`: what restores its
 * funds is not all in a phrase (a seed with no phrase, a Dash Core wallet's issued address ranges or a
 * raised lookahead), so it needs a backup file, until one is made. Any other wallet's file backup stays in
 * Settings ▸ Backups. The tile covers Send (`backupTileSlot`) until the backup is made. */
type SystemTile = "phrase" | "file";

const TILE_TEST_IDS: Record<SystemTile, string> = { phrase: "shortcut-phrase-backup", file: "shortcut-file-backup" };

function useSystemTile(walletId: string): SystemTile | null {
  const compact = useCompact();
  const facts = usePhraseBackups();
  const wallets = useWallets();
  const wallet = wallets.data?.find((w) => w.walletId === walletId);
  const phraseOnly = usePhraseOnly();
  if (!compact || !wallet || wallet.watchOnly) return null;
  if (phraseNotBackedUp(facts, wallet)) return "phrase";
  if (phraseOnly !== false) return null;
  return (!wallet.hasMnemonic || wallet.legacyIssued || wallet.raisedLookahead) && !fileBackedUp(walletId) ? "file" : null;
}

/** The slot the tile held once it has gone because the backup was made while Home was shown: the user's own
 * shortcut comes back there with a fade, the one thing on Home that moves. */
function useReturning(walletId: string, tile: SystemTile | null, slot: number): [number | null, () => void] {
  const [returning, setReturning] = useState<number | null>(null);
  const was = useRef({ walletId, tile, slot });
  useLayoutEffect(() => {
    if (was.current.walletId === walletId && was.current.tile && !tile) setReturning(was.current.slot);
    else if (tile || was.current.walletId !== walletId) setReturning(null);
    was.current = { walletId, tile, slot };
  }, [walletId, tile, slot]);
  return [returning, () => setReturning(null)];
}

/** Home's bar: the wallet's four shortcuts and the button that edits them. */
export function ShortcutCard({ walletId, network, shieldedActive, actions }: { walletId: string; network: NetworkInfo; shieldedActive: boolean; actions: ShortcutActions }) {
  const compact = useCompact();
  const t = useT();
  const ctx = useShortcutContext(walletId, network, shieldedActive);
  const saved = useUi((s) => s.prefs.homeShortcuts?.[walletId]);
  const bar = shownShortcuts(saved, ctx);
  const run = useRun(actions);
  const tile = useSystemTile(walletId);
  const tileSlot = tile ? backupTileSlot(bar) : -1;
  const [returning, returned] = useReturning(walletId, tile, tileSlot);
  const [editing, setEditing] = useState<number | null>(null);
  const press = useLongPress(setEditing);
  const card = useRef<HTMLElement>(null);
  useTitleFit(card, compact);
  return (
    <>
      <div className="shortcut-anchor">
      <nav
        ref={card}
        className="shortcut-card is-editable"
        aria-label={t("home.shortcuts.label")}
        data-testid="shortcut-card"
        onContextMenu={(e) => {
          e.preventDefault();
          const slot = Number((e.target as HTMLElement).closest<HTMLElement>("[data-slot]")?.dataset.slot ?? 0);
          setEditing(slot);
        }}
      >
        {bar.map((id, slot) =>
          tile && slot === tileSlot ? (
            <button
              key={tile}
              type="button"
              className="shortcut-item is-backup-tile"
              data-testid={TILE_TEST_IDS[tile]}
              data-slot={slot}
              {...press(slot)}
              onClick={() => (tile === "phrase" ? ui.set({ dialog: "recoveryPhrase", recoveryWallet: walletId, recoveryBackup: true }) : navigate("settings", { settingsTab: "backups" }))}
            >
              <ShortcutIcon id="backup" />
              <ShortcutName name={t("home.shortcuts.backupTile")} />
            </button>
          ) : (
            <button
              key={id}
              type="button"
              className={compact ? "shortcut-item" : `shortcut-item shortcut-${id}`}
              data-testid={`shortcut-${id}`}
              data-slot={slot}
              data-returning={returning === slot || undefined}
              onAnimationEnd={returning === slot ? returned : undefined}
              {...press(slot)}
              onClick={() => run(id)}
            >
              <ShortcutIcon id={id} />
              <ShortcutName name={shortcutTitle(t, id)} />
            </button>
          ),
        )}
        <button type="button" className="shortcut-edit" data-testid="shortcut-edit" aria-label={t("home.shortcuts.edit")} title={t("home.shortcuts.edit")} onClick={() => setEditing(0)}>
          <EditGlyph />
        </button>
      </nav>
      </div>
      {editing !== null && <ShortcutEditor walletId={walletId} ctx={ctx} bar={bar} tile={tile} held={tileSlot} initialSlot={editing} onClose={() => setEditing(null)} />}
    </>
  );
}

/** A touch drags a slot along the row and drops it where it is let go (the Move buttons do the same
 * for a keyboard or a screen reader). A phone's layout only; a mouse keeps its click. Slots run
 * right to left in a right-to-left language. */
function useSlotDrag(count: number, onDrop: (from: number, to: number) => void) {
  const [dragging, setDragging] = useState<{ from: number; dx: number; over: number } | null>(null);
  const live = useRef<{ pointer: number; x: number; from: number; left: number; width: number; rtl: boolean; over: number | null } | null>(null);
  const end = () => {
    live.current = null;
    setDragging(null);
  };
  const props = (i: number) => ({
    onPointerDown: (e: React.PointerEvent<HTMLElement>) => {
      if (e.pointerType === "mouse" || layoutClass() !== "compact" || live.current) return;
      const row = e.currentTarget.parentElement!.getBoundingClientRect();
      const rtl = getComputedStyle(e.currentTarget).direction === "rtl";
      live.current = { pointer: e.pointerId, x: e.clientX, from: i, left: row.left, width: row.width / count, rtl, over: null };
    },
    onPointerMove: (e: React.PointerEvent<HTMLElement>) => {
      const s = live.current;
      if (!s || e.pointerId !== s.pointer) return;
      const dx = e.clientX - s.x;
      if (s.over === null) {
        if (Math.abs(dx) < 8) return;
        try {
          e.currentTarget.setPointerCapture(e.pointerId);
        } catch {
          // A pointer the element cannot capture: the row's slots all follow the drag anyway.
        }
      }
      const at = Math.max(0, Math.min(count - 1, Math.floor((e.clientX - s.left) / s.width)));
      s.over = s.rtl ? count - 1 - at : at;
      setDragging({ from: s.from, dx, over: s.over });
    },
    onPointerUp: (e: React.PointerEvent<HTMLElement>) => {
      const s = live.current;
      if (!s || e.pointerId !== s.pointer) return;
      end();
      if (s.over === null) return;
      // The click that ends a drag would select the slot it began on: it is swallowed.
      swallowReleaseClick(400);
      if (s.over !== s.from) onDrop(s.from, s.over);
    },
    onPointerCancel: end,
  });
  return { dragging, props };
}

/** `tile`: the Back up tile covers slot `held`; the editor shows it there and changes only the other slots, and
 * the user's own shortcut under it stays where it was saved. */
function ShortcutEditor({ walletId, ctx, bar, tile, held, initialSlot, onClose }: { walletId: string; ctx: ShortcutContext; bar: ShortcutId[]; tile: SystemTile | null; held: number; initialSlot: number; onClose: () => void }) {
  const t = useT();
  const backend = useBackend();
  const launch = useLaunch();
  const [picked, setSlot] = useState(Math.min(initialSlot, bar.length - 1));
  // The tile's slot moves with the bar (the defaults, Send placed): the selection is never on it.
  const slot = tile ? selectedSlot(picked, held) : picked;
  // A change that would move or replace what the tile covers is refused here, not only by a disabled button.
  const allowed = (next: readonly ShortcutId[]) => !tile || keepsTile(bar, next);
  // One reason for every control the tile holds back, on a line shown from the editor's first frame.
  const whyId = useId();
  const tileWhy = tile ? t("home.shortcuts.editor.tileWhy") : null;
  const heldBack = (next: readonly ShortcutId[]) => (allowed(next) ? null : tileWhy);
  // CoinJoin, once offered, stays offered until the editor closes: replacing it does not take it away.
  const [coinJoinKept] = useState(ctx.coinJoin !== false);
  const offered = available({ ...ctx, coinJoin: coinJoinKept || ctx.coinJoin });
  const wallets = useWallets();
  const save = (next: ShortcutId[] | null) => {
    if (!allowed(next ?? shownShortcuts(undefined, ctx))) return;
    const known = wallets.data?.map((w) => w.walletId) ?? [];
    const map = withShortcuts(ui.get().prefs.homeShortcuts ?? {}, walletId, next, known);
    void savePrefs(backend, launch, { homeShortcuts: map }).catch(() => showToast(t("home.shortcuts.editor.failed")));
  };
  const isDefault = bar.join() === shownShortcuts(undefined, ctx).join();
  const compact = useCompact();
  const slots = useRef<HTMLDivElement>(null);
  useTitleFit(slots, compact);
  const { dragging, props: drag } = useSlotDrag(bar.length, (from, over) => {
    const to = over;
    if (to === from || !allowed(moveShortcutTo(bar, from, to))) return;
    device.haptic("light");
    save(moveShortcutTo(bar, from, to));
    setSlot(to);
  });
  return (
    <Sheet title={t("home.shortcuts.editor.title")} width="small" testId="shortcut-editor" onClose={onClose}>
      <div ref={slots} className="shortcut-slots" role="radiogroup" aria-label={t("home.shortcuts.editor.slots")} data-testid="shortcut-slots" data-dragging={dragging?.from}>
        {bar.map((id, i) =>
          tile && i === held ? (
            <button
              key={tile}
              type="button"
              role="radio"
              aria-checked={false}
              disabled
              className="shortcut-slot is-backup-tile"
              aria-describedby={whyId}
              data-testid={`shortcut-slot-${i}`}
              aria-label={t("home.shortcuts.editor.slot", { position: i + 1, name: t("home.shortcuts.backupTile") })}
            >
              <ShortcutIcon id="backup" />
              <ShortcutName name={t("home.shortcuts.backupTile")} />
            </button>
          ) : (
          <button
            key={`${i}-${id}`}
            type="button"
            role="radio"
            aria-checked={slot === i}
            className="shortcut-slot"
            data-drop={dragging && dragging.over === i && dragging.from !== i ? "" : undefined}
            style={dragging?.from === i ? { transform: `translateX(${dragging.dx}px) scale(1.06)`, zIndex: 1 } : undefined}
            {...drag(i)}
            data-testid={`shortcut-slot-${i}`}
            aria-label={t("home.shortcuts.editor.slot", { position: i + 1, name: shortcutTitle(t, id) })}
            onClick={() => {
              device.haptic("selection");
              setSlot(i);
            }}
          >
            <ShortcutIcon id={id} />
            <ShortcutName name={shortcutTitle(t, id)} />
          </button>
          ),
        )}
      </div>
      <div className="shortcut-move">
        <DashButton variant="tintedGray" size="small" data-testid="shortcut-move-left" disabled={slot === 0 || !allowed(moveShortcut(bar, slot, -1))} why={slot === 0 ? null : heldBack(moveShortcut(bar, slot, -1))} whyId={whyId} onClick={() => {
          save(moveShortcut(bar, slot, -1));
          setSlot(slot - 1);
        }}>
          {t("home.shortcuts.editor.moveLeft")}
        </DashButton>
        <DashButton variant="tintedGray" size="small" data-testid="shortcut-move-right" disabled={slot >= bar.length - 1 || !allowed(moveShortcut(bar, slot, 1))} why={slot >= bar.length - 1 ? null : heldBack(moveShortcut(bar, slot, 1))} whyId={whyId} onClick={() => {
          save(moveShortcut(bar, slot, 1));
          setSlot(slot + 1);
        }}>
          {t("home.shortcuts.editor.moveRight")}
        </DashButton>
      </div>
      {tileWhy && (
        <p className="field-hint shortcut-tile-why" id={whyId} data-testid="shortcut-tile-why">
          {tileWhy}
        </p>
      )}
      <h3 className="shortcut-choices-title" id="shortcut-choices-title">
        {t("home.shortcuts.editor.choose", { position: slot + 1 })}
      </h3>
      <ul className="shortcut-choices" role="list" aria-labelledby="shortcut-choices-title" data-testid="shortcut-choices">
        {offered.map((id) => {
          const at = bar.indexOf(id);
          return (
            <li key={id}>
              <button
                type="button"
                className="shortcut-choice"
                data-testid={`shortcut-choice-${id}`}
                disabled={!allowed(placeShortcut(bar, slot, id))}
                aria-describedby={allowed(placeShortcut(bar, slot, id)) ? undefined : whyId}
                aria-current={at === slot || undefined}
                onClick={() => {
                  device.haptic("selection");
                  save(placeShortcut(bar, slot, id));
                }}
              >
                <ShortcutIcon id={id} />
                <span className="shortcut-choice-text">
                  <span className="shortcut-choice-title">{shortcutTitle(t, id)}</span>
                  <span className="shortcut-choice-hint">{t(`home.shortcuts.hints.${id}`)}</span>
                </span>
                {at >= 0 &&
                  (compact ? (
                    <span className="shortcut-choice-on">
                      <span aria-hidden="true">✓</span>
                      <VisuallyHidden>{t("home.shortcuts.editor.onHome")}</VisuallyHidden>
                    </span>
                  ) : (
                    <span className="shortcut-choice-on">{at === slot ? "✓" : t("home.shortcuts.editor.onHome")}</span>
                  ))}
              </button>
            </li>
          );
        })}
      </ul>
      <div className="sheet-actions">
        <DashButton variant="filledBlue" data-testid="shortcut-editor-done" onClick={onClose}>
          {t("home.shortcuts.editor.done")}
        </DashButton>
        <DashButton variant="tintedGray" data-testid="shortcut-editor-reset" disabled={isDefault || !allowed(shownShortcuts(undefined, ctx))} why={isDefault ? null : heldBack(shownShortcuts(undefined, ctx))} whyId={whyId} onClick={() => save(null)}>
          {t("home.shortcuts.editor.reset")}
        </DashButton>
      </div>
    </Sheet>
  );
}
