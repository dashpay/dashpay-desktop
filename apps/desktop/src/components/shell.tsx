// The window shell (UX-SPEC §4.1, DASHPAY §4 R11): toolbar, sidebar and status bar.

import { wholePercentText } from "../format/sync";
import { useCallback, useEffect, useId, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import type { DashPayStatus, IdentitySummary, LockStatus, RegistrationStatus, SyncStatus, WalletSummary } from "../api/generated/types";
import { useBackend, type WalletDashPayInfo } from "../api/queries";
import { navigate, switchWallet, ui, useUi, type Route } from "../app/ui";
import { useBackHandler } from "../app/navigation";
import { useSheetDrag } from "./sheetDrag";
import { useClosing } from "./sheetExit";
import { useCompact } from "../app/layout";
import { useLaunch } from "../app/launch";
import { IS_MAC, isSidebarShortcut, sidebarShortcutLive, toggleSidebar } from "../app/sidebar";
import { useShownMainName } from "../dashpay/queries";
import { namesState, type NamesState } from "../dashpay/status";
import { accountLetters, accountName, groupName, shownName, walletGroups } from "../format/accounts";
import { walletAvatarLetter, walletDisplayName } from "../format/walletName";
import { useT, type Translate } from "../i18n";
import { useModel } from "../onboarding/model";
import { updatesModel } from "../settings/updates";
import { DashButton, DashLogo, EyeIcon } from "./basics";
import { VectorIcon } from "./icons/vector";
import { WalletName } from "./walletName";
import { WalletTotal } from "./walletTotal";
import { barSync, type SyncItem } from "../format/syncItems";
import { Avatar } from "../screens/contacts/Avatar";

interface SidebarItem {
  route: Route;
  /** 18 pt outline glyph in currentColor; macOS uses SF Symbols here (UX-SPEC §2.7). */
  icon: ReactNode;
}

const HOME: SidebarItem = { route: "home", icon: <path d="M3 9.5 10 3.5l7 6V17a1 1 0 0 1-1 1h-4v-5H8v5H4a1 1 0 0 1-1-1V9.5Z" /> };
const PAY: SidebarItem = { route: "pay", icon: <path d="M5 15 15 5M8 5h7v7" /> };
const RECEIVE: SidebarItem = { route: "receive", icon: <path d="M15 5 5 15m7 0H5V8" /> };
const CONTACTS_ICON = (
  <>
    <circle cx="10" cy="7" r="3" />
    <path d="M4 17c.6-3 3-4.5 6-4.5s5.4 1.5 6 4.5" />
  </>
);
const ACTIVITY: SidebarItem = { route: "activity", icon: <path d="M3 8a7 7 0 1 1 .5 5M3 4v4h4m3-2v4l3 2" /> };
const COINJOIN: SidebarItem = {
  route: "coinJoin",
  icon: (
    <>
      <circle cx="7.5" cy="10" r="4.5" />
      <circle cx="12.5" cy="10" r="4.5" />
    </>
  ),
};

/** Masternodes, last, when the wallet has something to do with them (MG-00 D1, MG-09 D3). */
const MASTERNODES: SidebarItem = {
  route: "masternodes",
  icon: (
    <>
      <rect x="3" y="3.5" width="14" height="5" rx="1" />
      <rect x="3" y="11.5" width="14" height="5" rx="1" />
      <path d="M6 6h.01M6 14h.01" />
    </>
  ),
};

/** Settings, last and apart: pinned to the foot of the sidebar (DEC-1058 #7). */
const SETTINGS: SidebarItem = {
  route: "settings",
  icon: (
    <>
      <path d="M3 6h3m4 0h7M3 14h7m4 0h3" />
      <circle cx="8" cy="6" r="2" />
      <circle cx="12" cy="14" r="2" />
    </>
  ),
};

const EXPLORE: SidebarItem = { route: "explore", icon: <path d="M10 3a7 7 0 1 0 0 14 7 7 0 0 0 0-14Zm3 4-2 4-4 2 2-4 4-2Z" /> };
const SWAP: SidebarItem = {
  route: "swap",
  icon: (
    <>
      <path d="M4 7h11m-3-3 3 3-3 3" />
      <path d="M16 13H5m3 3-3-3 3-3" />
    </>
  ),
};

const WALLETCONNECT: SidebarItem = {
  route: "walletConnect",
  icon: (
    <>
      <path d="M5.5 7.5a6.5 6.5 0 0 1 9 0" />
      <path d="M3 10.5l2.5 2.5 2.5-2.5 2 2 2-2 2.5 2.5 2.5-2.5" />
    </>
  ),
};

/** The sidebar's Contacts entry is Join DashPay until the wallet has an identity; a contested
 * username still has its identity, so it has Contacts (D11). */
export function sidebarJoins(status: DashPayStatus | undefined): boolean {
  return status?.kind === "noIdentity" || status?.kind === "registering";
}

export function sidebarItems(joined: boolean, explore: boolean, masternodesShown: boolean, walletConnect = false, trezor = false): SidebarItem[] {
  const contacts: SidebarItem = joined ? { route: "contacts", icon: CONTACTS_ICON } : { route: "joinDashPay", icon: CONTACTS_ICON };
  const primary = trezor ? [HOME, PAY, RECEIVE, ACTIVITY] : [HOME, PAY, RECEIVE, SWAP, contacts, ACTIVITY, COINJOIN];
  return [...primary, ...(explore ? [EXPLORE] : []), ...(walletConnect ? [WALLETCONNECT] : []), ...(masternodesShown ? [MASTERNODES] : [])];
}

/** Home, Pay, Receive, Contacts (Join DashPay while there is no identity; a badge for requests
 * waiting), Activity, CoinJoin and Explore when enabled (DASHPAY §4). */
export const badgeText = (n: number) => (n > 99 ? "99+" : String(n));

export function Sidebar({ joined, requests, masternodes, explore, walletConnect, trezor }: { trezor?: boolean; joined: boolean; requests: number; masternodes: { shown: boolean; badge: number }; explore: boolean; walletConnect?: boolean }) {
  const t = useT();
  const route = useUi((s) => s.route);
  const collapsed = useUi((s) => s.sidebarCollapsed);
  const navId = useId();
  const [tooltipDismissed, setTooltipDismissed] = useState(false);
  const enableTooltip = () => setTooltipDismissed(false);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setTooltipDismissed(true);
      if (e.defaultPrevented || !isSidebarShortcut(e, IS_MAC)) return;
      e.preventDefault();
      if (sidebarShortcutLive(e, document)) toggleSidebar();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  const shortcut = IS_MAC ? "⌘B" : "Ctrl+B";
  const toggleLabel = t(collapsed ? "shell.sidebar.expand" : "shell.sidebar.collapse", { shortcut });
  const items = sidebarItems(joined, explore, masternodes.shown, walletConnect, trezor);
  const badges: Partial<Record<Route, number>> = { contacts: requests, masternodes: masternodes.badge };
  const item = (item: SidebarItem) => {
    const title = t(`routes.${item.route}`);
    const current = item.route === route;
    const count = badges[item.route] ?? 0;
    const badge = count > 0 ? count : null;
    return (
      <li key={item.route} className="sidebar-entry" data-group-end={item === SWAP || undefined} onPointerEnter={enableTooltip}>
        <button
          type="button"
          className={`sidebar-item ${current ? "is-current" : ""}`}
          data-testid={`sidebar-${item.route}`}
          aria-current={current ? "page" : undefined}
          onClick={() => navigate(item.route)}
        >
          <svg className="sidebar-icon" viewBox="0 0 20 20" aria-hidden="true">
            {item.icon}
          </svg>
          <span className="sidebar-title">
            {title}
          </span>
          {badge !== null && (
            <span className="sidebar-badge" data-testid={`sidebar-${item.route}-badge`} aria-label={t("shell.sidebar.waiting", { count: badge })}>
              {badgeText(badge)}
            </span>
          )}
        </button>
        {collapsed && <SidebarTooltip>{title}</SidebarTooltip>}
      </li>
    );
  };
  return (
    <nav
      className={collapsed ? "sidebar is-collapsed" : "sidebar"}
      aria-label={t("shell.sidebar.label")}
      data-testid="sidebar"
      data-tooltip-dismissed={tooltipDismissed || undefined}
      onFocus={enableTooltip}
    >
      <div className="sidebar-entry sidebar-header" onPointerEnter={enableTooltip}>
        <button type="button" className="sidebar-toggle" data-testid="sidebar-toggle" aria-label={toggleLabel} aria-expanded={!collapsed} aria-controls={navId} onClick={toggleSidebar}>
          <svg className="sidebar-icon" viewBox="0 0 20 20" aria-hidden="true">
            {!collapsed && <path d="M7.5 4h-3a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h3Z" fill="currentColor" fillOpacity=".24" stroke="none" />}
            <rect x="2.5" y="4" width="15" height="12" rx="2" />
            <path d="M7.5 4v12" />
          </svg>
        </button>
        {!collapsed && <span className="sidebar-heading">{t("shell.toolbar.wallet")}</span>}
        <SidebarTooltip>{toggleLabel}</SidebarTooltip>
      </div>
      <div className="sidebar-nav" id={navId}>
        <ul role="list" className="sidebar-list">
          {items.map(item)}
        </ul>
        <ul role="list" className="sidebar-list sidebar-foot">
          <UpdateShortcut collapsed={collapsed} onPointerEnter={enableTooltip} />
          {item(SETTINGS)}
        </ul>
      </div>
    </nav>
  );
}

function UpdateShortcut({ collapsed, onPointerEnter }: { collapsed: boolean; onPointerEnter: () => void }) {
  const t = useT();
  const model = useModel(updatesModel(useBackend()));
  useEffect(() => {
    if (!model.status) void model.load();
  }, [model]);
  const { kind } = model.view;
  if (kind !== "found" && kind !== "downloaded" && kind !== "installed") return null;
  const restart = kind === "installed";
  const label = t(restart ? "shell.sidebar.restartToUpdate" : "shell.sidebar.updateAvailable");
  return (
    <li className="sidebar-entry sidebar-update" onPointerEnter={onPointerEnter}>
      <DashButton variant="filledBlue" size="small" data-testid="sidebar-update" onClick={() => navigate("settings", { settingsTab: "about", focusUpdates: true })}>
        <svg className="sidebar-icon" viewBox="0 0 20 20" aria-hidden="true">
          {restart ? <path d="M3 8a7 7 0 1 1 1 6M3 3v5h5" /> : <path d="M10 2v10m-4-4 4 4 4-4M3 13v3a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-3" />}
        </svg>
        <span className={collapsed ? "sr-only" : undefined}>{label}</span>
      </DashButton>
      {collapsed && <SidebarTooltip>{label}</SidebarTooltip>}
    </li>
  );
}

function SidebarTooltip({ children }: { children: string }) {
  return <span className="sidebar-tooltip" role="tooltip" aria-hidden="true">{children}</span>;
}

export function LockIcon() {
  return (
    <svg viewBox="0 0 20 20" aria-hidden="true" className="toolbar-icon">
      <rect x="4.5" y="9" width="11" height="8" rx="1.5" />
      <path d="M7 9V6.5a3 3 0 0 1 6 0V9" />
    </svg>
  );
}

export function BellIcon() {
  return (
    <svg viewBox="0 0 20 20" aria-hidden="true" className="toolbar-icon">
      <path d="M5 14V9a5 5 0 0 1 10 0v5l1.5 1.5h-13L5 14Z" />
      <path d="M8.5 17.5h3" />
    </svg>
  );
}

/** What the identity chip shows (DASHPAY §4): a registration's progress, or the main identity,
 * which opens My Profile. `null` hides it: with no identity (Home's card and the sidebar lead to
 * Join DashPay; a watch-only wallet cannot join, DP1-08 D3), while DashPay starts or is
 * unavailable, or after a status read that failed (D24).
 * `names`: what the main identity's names say (DP1-08 D23). */
export type ChipState =
  /** `label`: the registration's username once its row is read (DP1-08 S11). */
  | { kind: "registering"; label: string | null }
  | { kind: "contest"; label: string }
  | { kind: "identity"; identity: string; username: string | null; names: NamesState }
  | null;

export function chipState(
  status: DashPayStatus | undefined,
  main: IdentitySummary | undefined,
  registration?: RegistrationStatus,
): ChipState {
  switch (status?.kind) {
    case "registering":
      return { kind: "registering", label: registration?.draft === status.draft ? registration.label : null };
    case "contestPending":
      return { kind: "contest", label: status.label };
    case "ready":
      return { kind: "identity", identity: status.main, username: main?.mainName ?? null, names: namesState(main) };
    default:
      return null;
  }
}

function ChevronIcon({ open }: { open: boolean }) {
  return (
    <svg viewBox="0 0 12 12" aria-hidden="true" className={`toolbar-wallet-chevron ${open ? "is-open" : ""}`}>
      <path d="M3 4.5 6 7.5l3-3" />
    </svg>
  );
}

function CheckIcon() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true" className="wallet-menu-check">
      <path d="M3.5 8.5 6.5 11.5 12.5 4.5" />
    </svg>
  );
}

function chipText(t: Translate, chip: Exclude<ChipState, { kind: "identity" } | null>): ReactNode {
  switch (chip.kind) {
    case "contest":
      return t.rich("shell.toolbar.contestPending", { name: <span className="verbatim">{`@${chip.label}`}</span> });
    case "registering":
      return chip.label ? t.rich("shell.toolbar.registeringName", { name: <span className="verbatim">{`@${chip.label}`}</span> }) : t("shell.toolbar.registering");
  }
}

type MenuFocusTarget = "active" | "first" | "last";

/** A wallet or account in the switcher's menu; the selected one keeps the trigger's username. */
function WalletMenuItem({
  wallet,
  nested,
  identity,
  selected,
  liveName,
  onSelect,
}: {
  wallet: WalletSummary;
  /** Under its wallet's name, among its other accounts. */
  nested: boolean;
  identity: string | null;
  selected: boolean;
  liveName: string | null;
  onSelect: () => void;
}) {
  const launch = useLaunch();
  const shown = useShownMainName(wallet.walletId, liveName);
  const name = nested ? accountName(wallet, shown) : walletDisplayName(wallet, shown);
  return (
    <button
      type="button"
      role="menuitemradio"
      aria-checked={selected}
      className={`wallet-menu-item ${selected ? "is-current" : ""}`}
      data-testid={`toolbar-wallet-option-${wallet.walletId.slice(0, 8)}`}
      data-wallet-id={wallet.walletId}
      onClick={onSelect}
    >
      <Avatar letters={nested ? accountLetters(wallet, name) : walletAvatarLetter(name)} size="chip" identity={identity} own walletId={wallet.walletId} />
      <span className="wallet-menu-text">
        <WalletName className="wallet-menu-name" name={name} />
        {launch && <WalletTotal walletId={wallet.walletId} network={launch.network} className="wallet-menu-balance" testId="toolbar-wallet-balance" />}
      </span>
      {selected && <CheckIcon />}
    </button>
  );
}

export function WalletSwitcher({
  wallets,
  current,
  chip,
  walletDashPay,
}: {
  wallets: WalletSummary[];
  current: WalletSummary | undefined;
  chip: ChipState;
  walletDashPay?: ReadonlyMap<string, WalletDashPayInfo>;
}) {
  const t = useT();
  const compact = useCompact();
  const [open, setOpen] = useState(false);
  const [focusTarget, setFocusTarget] = useState<MenuFocusTarget>("active");
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const menuId = useId();

  const close = useCallback(({ refocus = true }: { refocus?: boolean } = {}) => {
    setOpen(false);
    if (refocus) triggerRef.current?.focus();
  }, []);

  const openMenu = useCallback((target: MenuFocusTarget) => {
    setFocusTarget(target);
    setOpen(true);
  }, []);

  // A phone's menu slides back down as it closes, inert from its first closing frame.
  const exit = useClosing(open, compact);
  // System back (compact layout) folds the menu first.
  useBackHandler(open, () => close({ refocus: false }));
  // A phone's menu is a sheet: its grabber drags it down and away, as every sheet's does.
  useSheetDrag(menuRef, compact && open, true, () => close({ refocus: false }));

  const currentId = current?.walletId ?? null;
  const currentInfo = currentId ? walletDashPay?.get(currentId) : undefined;
  const currentMainName = useShownMainName(currentId, currentInfo?.mainName ?? (chip?.kind === "identity" ? chip.username : null));
  const prevWalletId = useRef<string | null>(currentId);
  useEffect(() => {
    if (prevWalletId.current !== currentId) {
      prevWalletId.current = currentId;
      setOpen(false);
    }
  }, [currentId]);

  useEffect(() => {
    if (!open) return;
    const menu = menuRef.current;
    if (menu) {
      const items = Array.from(menu.querySelectorAll<HTMLElement>('[role="menuitemradio"], [role="menuitem"]'));
      if (items.length > 0) {
        const target =
          focusTarget === "last"
            ? items[items.length - 1]
            : focusTarget === "active"
              ? (menu.querySelector<HTMLElement>('[role="menuitemradio"][aria-checked="true"]') ?? items[0])
              : items[0];
        target?.focus();
      }
    }
    const onDown = (e: MouseEvent) => {
      if (!rootRef.current?.contains(e.target as Node)) close({ refocus: false });
    };
    const onFocus = (e: FocusEvent) => {
      const target = e.target as Node | null;
      if (target && target !== document.body && !rootRef.current?.contains(target)) close({ refocus: false });
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("focusin", onFocus);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("focusin", onFocus);
    };
  }, [open, focusTarget, close]);

  if (!current) return null;

  const currentIdentity = currentInfo?.identity ?? (chip?.kind === "identity" ? chip.identity : null);
  const displayName = shownName(current, wallets, currentMainName);
  const several = walletGroups(wallets).some((g) => g.accounts.length > 1 && g.accounts.some((w) => w.walletId === current.walletId));
  const letters = several ? accountLetters(current, accountName(current, currentMainName)) : walletAvatarLetter(displayName);

  const onTriggerKeyDown = (e: ReactKeyboardEvent<HTMLButtonElement>) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      openMenu("first");
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      openMenu("last");
    }
  };

  const onMenuKeyDown = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    const items = Array.from(menuRef.current?.querySelectorAll<HTMLElement>('[role="menuitemradio"], [role="menuitem"]') ?? []);
    if (e.key === "Escape") {
      e.preventDefault();
      close({ refocus: true });
      return;
    }
    if (e.key === "Tab") {
      close({ refocus: false });
      return;
    }
    if (items.length === 0) return;
    const index = items.indexOf(document.activeElement as HTMLElement);
    if (e.key === "ArrowDown") {
      e.preventDefault();
      items[(index + 1 + items.length) % items.length]?.focus();
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      items[(index - 1 + items.length) % items.length]?.focus();
    } else if (e.key === "Home") {
      e.preventDefault();
      items[0]?.focus();
    } else if (e.key === "End") {
      e.preventDefault();
      items[items.length - 1]?.focus();
    }
  };

  return (
    <div ref={rootRef} className="toolbar-wallet-switcher">
      <button
        ref={triggerRef}
        type="button"
        className="identity-chip toolbar-wallet-trigger"
        data-testid="toolbar-wallet-picker"
        data-wallet-id={current.walletId}
        aria-label={t("shell.toolbar.walletNamed", { name: displayName })}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? menuId : undefined}
        onClick={() => (open ? close({ refocus: false }) : openMenu("active"))}
        onKeyDown={onTriggerKeyDown}
      >
        <Avatar letters={letters} size="chip" identity={currentIdentity} own walletId={current.walletId} />
        {/* A phone has room for the account only; its menu names the wallet above it. */}
        <WalletName className="toolbar-wallet-name" name={compact && several ? accountName(current, currentMainName) : displayName} />
        <ChevronIcon open={open} />
      </button>
      {/* A phone draws the menu as a bottom sheet over this scrim; a tap on it closes the menu. */}
      {exit.shown && <div className="compact-only wallet-menu-scrim" aria-hidden="true" data-closing={exit.closing || undefined} onClick={() => close({ refocus: false })} />}
      {exit.shown && (
        <div
          ref={menuRef}
          id={menuId}
          role="menu"
          className="wallet-menu"
          data-closing={exit.closing || undefined}
          inert={exit.closing}
          onAnimationEnd={(e) => exit.closing && e.target === e.currentTarget && exit.end()}
          data-testid="toolbar-wallet-menu"
          aria-label={t("shell.toolbar.wallet")}
          onKeyDown={onMenuKeyDown}
        >
          {/* A phone's menu is a sheet: it names itself, and its actions read as rows (an icon, a chevron). */}
          <div className="compact-only sheet-header wallet-menu-header">
            <span className="sheet-header-side" />
            <span className="sheet-title wallet-menu-title" aria-hidden="true">
              {t("settings.tabs.wallets")}
            </span>
            <span className="sheet-header-side">
              <button type="button" className="sheet-close" aria-label={t("components.sheet.close")} data-testid="toolbar-wallet-menu-close" onClick={() => close({ refocus: true })}>
                <svg viewBox="0 0 20 20" aria-hidden="true">
                  <path d="M5 5l10 10M15 5 5 15" />
                </svg>
              </button>
            </span>
          </div>
          <div className="wallet-menu-wallets">
            {walletGroups(wallets).map(({ wallet, accounts }) => {
              const nested = accounts.length > 1;
              const items = accounts.map((w) => {
                const selected = w.walletId === current.walletId;
                const info = walletDashPay?.get(w.walletId);
                return (
                  <WalletMenuItem
                    key={w.walletId}
                    wallet={w}
                    nested={nested}
                    identity={selected ? currentIdentity : (info?.identity ?? null)}
                    selected={selected}
                    liveName={info?.mainName ?? (selected && chip?.kind === "identity" ? chip.username : null)}
                    onSelect={() => {
                      close({ refocus: true });
                      if (!selected) switchWallet(w.walletId);
                    }}
                  />
                );
              });
              if (!nested) return items;
              return (
                <div key={wallet.walletId} role="group" aria-label={groupName(wallet)} className="wallet-menu-group" data-testid={`toolbar-wallet-group-${wallet.walletId.slice(0, 8)}`}>
                  <WalletName className="wallet-menu-group-name" name={groupName(wallet)} />
                  {items}
                </div>
              );
            })}
          </div>
          <div role="separator" className="wallet-menu-sep" />
          {(chip?.kind === "identity" || chip?.kind === "contest") && (
            <button
              type="button"
              role="menuitem"
              className="wallet-menu-item wallet-menu-action"
              data-testid="toolbar-menu-profile"
              onClick={() => {
                close({ refocus: false });
                navigate("profile");
              }}
            >
              <VectorIcon name="person" size={20} className="compact-only wallet-menu-action-icon" />
              <span>{chip.kind === "contest" ? chipText(t, chip) : t("shell.toolbar.myProfile")}</span>
              <VectorIcon name="chevronRight" size={18} className="compact-only wallet-menu-action-chevron" />
            </button>
          )}
          {chip?.kind === "registering" && (
            <button
              type="button"
              role="menuitem"
              className="wallet-menu-item wallet-menu-action"
              data-testid="toolbar-menu-registering"
              onClick={() => {
                close({ refocus: false });
                navigate("joinDashPay");
              }}
            >
              <VectorIcon name="person" size={20} className="compact-only wallet-menu-action-icon" />
              <span>{chipText(t, chip)}</span>
              <VectorIcon name="chevronRight" size={18} className="compact-only wallet-menu-action-chevron" />
            </button>
          )}
          {/* A phone lists the marketplace under the profile on More. */}
          {!compact && (
            <button
              type="button"
              role="menuitem"
              className="wallet-menu-item wallet-menu-action"
              data-testid="toolbar-menu-marketplace"
              onClick={() => {
                close({ refocus: false });
                navigate("marketplace");
              }}
            >
              <VectorIcon name="marketplace" size={20} className="compact-only wallet-menu-action-icon" />
              <span>{t("routes.marketplace")}</span>
              <VectorIcon name="chevronRight" size={18} className="compact-only wallet-menu-action-chevron" />
            </button>
          )}
          <button
            type="button"
            role="menuitem"
            className="wallet-menu-item wallet-menu-action"
            data-testid="toolbar-menu-manage-wallets"
            onClick={() => {
              close({ refocus: false });
              navigate("settings", { settingsTab: "wallets" });
            }}
          >
            <VectorIcon name="settings" size={20} className="compact-only wallet-menu-action-icon" />
            <span>{t("shell.toolbar.manageWallets")}</span>
            <VectorIcon name="chevronRight" size={18} className="compact-only wallet-menu-action-chevron" />
          </button>
        </div>
      )}
    </div>
  );
}

export function Toolbar({
  wallets,
  wallet,
  chip,
  walletDashPay,
  unread,
  canLock,
  onLock,
  bellPanel,
  bellOwner,
}: {
  wallets: WalletSummary[];
  wallet: WalletSummary | undefined;
  chip: ChipState;
  walletDashPay?: ReadonlyMap<string, WalletDashPayInfo>;
  /** Unread DashPay events (the bell's badge); `null` while unknown or without an identity. */
  unread: number | null;
  canLock: boolean;
  onLock: () => void;
  /** The bell's popover (DP2-09 D11), given its id and `close`; without it the bell opens the
   * Notifications page. */
  bellPanel?: (id: string, close: (o?: { refocus?: boolean }) => void) => ReactNode;
  /** Whose bell `bellPanel` is (wallet and identity): another owner closes it (DP2-09 D27). */
  bellOwner?: string;
}) {
  const t = useT();
  const discreet = useUi((s) => s.discreet);
  const bellLabel = unread ? t("shell.toolbar.notificationsUnread", { count: unread }) : t("shell.toolbar.notifications");
  const discreetLabel = discreet ? t("shell.toolbar.showBalance") : t("shell.toolbar.hideBalance");
  // The owner whose bell is open: a switch of wallet (or main identity) while it is open, with the
  // keyboard, closes it rather than opening, and marking read, the next owner's (D27).
  const [openFor, setOpenFor] = useState<string | null>(null);
  if (openFor !== null && openFor !== bellOwner) setOpenFor(null);
  const bell = useRef<HTMLButtonElement>(null);
  const panelId = useId();
  const closeBell = useCallback(({ refocus = true }: { refocus?: boolean } = {}) => {
    setOpenFor(null);
    if (refocus) bell.current?.focus();
  }, []);
  const open = openFor !== null && openFor === bellOwner && !!bellPanel;
  return (
    <header className="toolbar" data-testid="toolbar">
      <span className="toolbar-start">
        <DashLogo className="toolbar-brand" />
        <WalletSwitcher wallets={wallets} current={wallet} chip={chip} walletDashPay={walletDashPay} />
      </span>
      <span className="toolbar-actions">
        <span className="toolbar-bell" data-bell>
          <button
            type="button"
            className="toolbar-button"
            data-testid="toolbar-bell"
            aria-label={bellLabel}
            title={bellLabel}
            ref={bell}
            aria-haspopup={bellPanel ? "dialog" : undefined}
            aria-expanded={bellPanel ? open : undefined}
            aria-controls={open ? panelId : undefined}
            onClick={() => (bellPanel ? setOpenFor(open ? null : (bellOwner ?? null)) : navigate("notifications"))}
          >
            <BellIcon />
          </button>
          {!!unread && (
            <span className="toolbar-badge" data-testid="toolbar-bell-badge" aria-hidden="true">
              {badgeText(unread)}
            </span>
          )}
          {open && bellPanel(panelId, closeBell)}
        </span>
        <button
          type="button"
          className="toolbar-button"
          data-testid="toolbar-discreet"
          aria-pressed={discreet}
          aria-label={discreetLabel}
          title={discreetLabel}
          onClick={() => ui.set({ discreet: !ui.get().discreet })}
        >
          <EyeIcon hidden={discreet} />
        </button>
        <button
          type="button"
          className="toolbar-button"
          data-testid="toolbar-lock"
          aria-label={t("shell.toolbar.lockWallet")}
          title={t("shell.toolbar.lockWallet")}
          disabled={!canLock}
          onClick={onLock}
        >
          <LockIcon />
        </button>
      </span>
    </header>
  );
}

export function StatusBar({
  sync,
  items = [],
  lock,
  unitName,
  hd,
  trezor,
  onUnlock,
  onSync,
  governance = null,
}: {
  sync: SyncStatus | undefined;
  /** Platform's and Shielded's syncs for the open wallet (`useSyncItems`): the bar says Synced only
   * once they are done too. */
  items?: readonly (SyncItem | null)[];
  lock: LockStatus | undefined;
  unitName: string;
  hd: boolean;
  trezor?: boolean;
  /** Opens the unlock sheet: the lock state is a button while unlocked for mixing only (U-02 D12). */
  onUnlock: () => void;
  /** Opens Sync progress. */
  onSync?: () => void;
  /** Masternodes' voting item (MG-09 D7), before the sync state as in MG-00's frame. */
  governance?: ReactNode;
}) {
  const t = useT();
  const { locale } = useBackend();
  const bar = barSync(sync, items);
  const percentText = bar.percent !== null ? wholePercentText(bar.percent, locale) : null;
  const syncLabel =
    percentText !== null
      ? t("shell.status.showSyncPercent", { state: bar.text, percent: percentText })
      : t("shell.status.showSyncState", { state: bar.text });
  const buttonText = bar.button && t(`shell.status.${bar.button}`);
  const lockText = lock && !(trezor && lock.state === "noKeys") && t(`shell.status.lock.${lock.state}`);
  return (
    <footer className="status-bar" data-testid="status-bar">
      <span className="status-left" data-sync={bar.button}>
        {onSync ? (
          <>
            <button
              type="button"
              className="status-sync-trigger"
              data-testid="status-sync-trigger"
              title={t("shell.status.showSync")}
              aria-label={syncLabel}
              onClick={onSync}
            >
              <span className="status-state" data-testid="status-state">{bar.text}</span>
              {bar.percent !== null && (
                <>
                  <span aria-hidden="true">{percentText}</span>
                  <progress className="status-progress" max={100} value={bar.percent} aria-hidden="true" />
                </>
              )}
            </button>
            <span role="status" className="sr-only">
              {bar.text}
            </span>
          </>
        ) : (
          <>
            <span role="status" className="status-state" data-testid="status-state">
              {bar.text}
            </span>
            {bar.percent !== null && (
              <>
                <span aria-hidden="true">{percentText}</span>
                <progress className="status-progress" max={100} value={bar.percent} aria-label={t("shell.status.syncProgress")} />
              </>
            )}
          </>
        )}
      </span>
      <span className="status-right">
        <span>{unitName}</span>
        {hd && <span>{t(trezor ? "onboarding.hardware.name" : "shell.status.hd")}</span>}
        {lock?.state === "unlockedMixingOnly" ? (
          <DashButton variant="tintedBlue" size="small" className="status-unlock" data-testid="status-unlock" title={t("shell.status.unlockFully")} onClick={onUnlock}>
            {lockText}
          </DashButton>
        ) : (
          lockText && <span>{lockText}</span>
        )}
        {sync && <span>{t("shell.status.peers", { count: sync.connectedPeers })}</span>}
        {governance}
        {buttonText &&
          (onSync ? (
            <button type="button" className="status-button" data-testid="status-sync" title={t("shell.status.showSync")} onClick={onSync}>
              {buttonText}
            </button>
          ) : (
            <span>{buttonText}</span>
          ))}
      </span>
    </footer>
  );
}
