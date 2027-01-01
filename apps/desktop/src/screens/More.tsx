// More (compact layout): every destination the tab bar leaves out, as a phone's grouped list. The
// DashPay profile (or the way to join) heads it; then what everyone uses (Spend & buy, Swap on
// mainnet, CoinJoin, Security, Settings, Help & support); then the wallet's state; then Advanced
// (Masternodes, Tools, WalletConnect). Settings, Tools, Help & support and Advanced are lists of
// their own, pushed over the hub. One search finds every
// destination wherever it lives, Advanced or not, and each row opens its page on the stack; Back
// returns to the list it was opened from.

import { useDeferredValue, useEffect, useRef, useState } from "react";
import { useRowFit } from "../components/adaptive";
import { setOpenSection, useOpenSection, type Section } from "./moreSection";
import type { WalletSummary } from "../api/generated/types";
import { useBackend } from "../api/queries";
import { useRestoredGate } from "../api/restoreGate";
import { useLaunch } from "../app/App";
import { useCoinJoinAsked } from "../app/coinJoinAsked";
import { device } from "../app/device";
import { useSubPage } from "../app/navigation";
import type { SettingsTab, ToolsTab } from "../app/ui";
import { navigate, openExplore, ui, useUi } from "../app/ui";
import { VectorIcon, type VectorName } from "../components/icons/vector";
import { badgeText, type ChipState } from "../components/shell";
import { copyWithToast } from "../components/toast";
import { walletAvatarLetter } from "../format/walletName";
import { pricesSettled } from "../fiat/consent";
import { useRates } from "../fiat/rates";
import { useT } from "../i18n";
import { useModel } from "../onboarding/model";
import { Avatar } from "./contacts/Avatar";
import { FailedLink, fullBuild, LinkOpener, SupportSheet, versionWithCommit } from "./settings/About";
import { SearchField } from "../components/SearchField";

export interface MoreProps {
  wallet: WalletSummary | undefined;
  /** The DashPay state the top bar's chip reads: the profile card follows it. */
  chip: ChipState;
  joined: boolean;
  explore: boolean;
  walletConnect: boolean;
  masternodes: { shown: boolean; badge: number; voting?: boolean; own?: boolean };
  canLock: boolean;
  onLock: () => void;
  /** Unlocked for mixing only: More offers the full unlock the status bar offers on a desktop. */
  mixingOnly: boolean;
  syncText: string;
}

interface Row {
  id: string;
  title: string;
  /** A line under the title, only where the title alone would mislead. */
  hint?: string;
  /** Words search finds the row by, beyond its title. */
  about?: string;
  value?: string;
  /** Every value the row may show: its value cell keeps the widest one's room from the first frame,
   * so a value that arrives or changes moves nothing. */
  valueRoom?: string[];
  badge?: number;
  icon: VectorName;
  tone?: "blue" | "green" | "orange" | "deep" | "gray";
  run: () => void;
  /** A list of its own: the row's chevron leads to more rows, not to a page. */
  section?: boolean;
  /** What the row's end shows: a chevron for a page (the default), nothing for an action done in
   * place or in a sheet, an arrow for a page that opens in the browser. */
  kind?: "page" | "action" | "external";
}

/** The phone's Settings hub: Security is More's own row, not the hub's too; Local currency is a row
 * of its own, one tap from the hub. */
const SETTINGS_TABS: Exclude<SettingsTab, "security">[] = ["general", "currency", "wallets", "coinjoin", "backups", "advanced", "about"];
const TOOLS_TABS: ToolsTab[] = ["information", "console", "peers", "repair", "addressBook", "signVerify", "psbt", "coinSelection"];

/** The rows' glyphs, from the phone's vector set (components/icons/vector.tsx). */
const ICONS = {
  swap: "swap",
  coinJoin: "coinJoin",
  explore: "explore",
  masternodes: "masternodes",
  walletConnect: "walletConnect",
  profile: "person",
  notifications: "bell",
  marketplace: "marketplace",
  usernameVoting: "check",
  settings: "settings",
  security: "security",
  help: "help",
  tools: "tools",
  lock: "lock",
  sync: "sync",
  eye: "eye",
  chat: "chat",
  flag: "flag",
  globe: "globe",
  code: "code",
  info: "info",
} satisfies Record<string, VectorName>;

/** The widest currency codes (ISO 4217: the most W and M): Local currency's row keeps their room. */
const WIDEST_CODES = ["MWK", "ZMW", "MMK", "KWD", "TWD", "AWG", "WST", "MXN"];

const SETTINGS_ICONS: Record<SettingsTab, { icon: VectorName; tone: Row["tone"] }> = {
  general: { icon: ICONS.settings, tone: "gray" },
  currency: { icon: "currency", tone: "green" },
  security: { icon: ICONS.security, tone: "blue" },
  wallets: { icon: "wallet", tone: "green" },
  coinjoin: { icon: ICONS.coinJoin, tone: "deep" },
  backups: { icon: "backup", tone: "blue" },
  advanced: { icon: "sliders", tone: "gray" },
  about: { icon: ICONS.info, tone: "gray" },
};

const TOOLS_ICONS: Record<ToolsTab, VectorName> = {
  information: "list",
  console: "console",
  peers: "peers",
  repair: "bandage",
  addressBook: "addressBook",
  signVerify: "signVerify",
  psbt: "document",
  coinSelection: "coins",
};

const Chevron = () => <VectorIcon name="chevronRight" size={18} className="more-row-chevron ph-item-chevron" />;

const External = () => <VectorIcon name="external" size={18} className="more-row-chevron more-row-external ph-item-chevron" />;

/** A card a screen or more below the top of a phone's Advanced (Network, Connected apps): its search
 * result opens Advanced there, once the card is drawn (settings/settingsFocus.ts). */
const openAdvancedAt = (testId: string) => () => navigate("settings", { settingsTab: "advanced", settingsFocus: testId });

function RowIcon({ row }: { row: Pick<Row, "icon" | "tone"> }) {
  return (
    <span className={`more-row-icon is-${row.tone ?? "blue"}`}>
      <VectorIcon name={row.icon} size={20} />
    </span>
  );
}

function MoreRow({ row }: { row: Row }) {
  // Not beside a value with a hint, nor a held value: their text would count as the row's own.
  const plain = !row.valueRoom && !(row.hint && row.value);
  const button = useRef<HTMLButtonElement>(null);
  useRowFit(button, plain);
  return (
    <li>
      <button ref={plain ? button : undefined} type="button" className="more-row ph-item ph-row" data-testid={`more-${row.id}`} onClick={row.run}>
        <RowIcon row={row} />
        <span className="more-row-text ph-item-title ph-stack">
          <span className="more-row-title">{row.title}</span>
          {row.hint && <span className="more-row-hint ph-item-note">{row.hint}</span>}
        </span>
        {row.valueRoom ? (
          <span className="more-row-value ph-item-value more-row-value-room">
            {row.valueRoom.map((room) => (
              <span key={room} className="more-row-value-sizer" aria-hidden="true">
                {room}
              </span>
            ))}
            <bdi>{row.value}</bdi>
          </span>
        ) : (
          row.value && (
            <span className="more-row-value ph-item-value">
              <bdi>{row.value}</bdi>
            </span>
          )
        )}
        {!!row.badge && <span className="toolbar-badge more-row-badge">{badgeText(row.badge)}</span>}
        {row.kind === "external" ? <External /> : row.kind !== "action" && <Chevron />}
      </button>
    </li>
  );
}

function Group({ id, title, rows }: { id: string; title?: string; rows: Row[] }) {
  if (rows.length === 0) return null;
  return (
    <section className="more-section" aria-labelledby={title ? `more-${id}-title` : undefined} data-testid={`more-group-${id}`}>
      {title && (
        <h2 className="more-section-title" id={`more-${id}-title`}>
          {title}
        </h2>
      )}
      <ul className="more-group" role="list">
        {rows.map((r) => (
          <MoreRow key={r.id} row={r} />
        ))}
      </ul>
    </section>
  );
}

/** The hub's first card: the DashPay profile once there is one (or the status that would say so is
 * still loading), else the way to join, once. */
/** Whether More's profile row leads to the profile, not to Join: a username (or one in contest), or a
 * status that proves nothing yet about one (startup, loading). */
const hasProfile = (chip: ChipState, joined: boolean) => (joined && chip?.kind !== "registering") || chip?.kind === "identity" || chip?.kind === "contest";

function ProfileCard({ wallet, chip, joined }: { wallet: WalletSummary | undefined; chip: ChipState; joined: boolean }) {
  const t = useT();
  const named = chip === null ? null : chip.kind === "identity" ? chip.username : chip.label;
  const profile = hasProfile(chip, joined);
  const title = named ? `@${named}` : profile ? t("routes.profile") : t("routes.joinDashPay");
  const pending = !profile && chip?.kind === "registering";
  return (
    <button type="button" className="more-profile" data-testid={profile ? "more-profile" : "more-joinDashPay"} onClick={() => navigate(profile ? "profile" : "joinDashPay")}>
      {chip?.kind === "identity" ? (
        <Avatar letters={walletAvatarLetter(named ?? wallet?.name ?? "?")} size="pane" identity={chip.identity} own walletId={wallet?.walletId} />
      ) : (
        <span className="more-profile-join" aria-hidden="true">
          <VectorIcon name={ICONS.profile} size={28} />
        </span>
      )}
      <span className="more-row-text">
        <span className="more-profile-title">
          <bdi>{title}</bdi>
        </span>
        {pending && <span className="more-row-hint">{t("shell.mobile.more.profilePending")}</span>}
      </span>
      <Chevron />
    </button>
  );
}

export function MorePage({ wallet, chip, joined, explore, walletConnect, masternodes, canLock, onLock, mixingOnly, syncText }: MoreProps) {
  const t = useT();
  const launch = useLaunch();
  const backend = useBackend();
  const [opener] = useState(() => new LinkOpener(backend));
  useModel(opener);
  const discreet = useUi((s) => s.discreet);
  const [query, setQuery] = useState("");
  const [support, setSupport] = useState(false);
  const q = useDeferredValue(query).trim().toLocaleLowerCase();
  const section = useOpenSection();
  // Local currency's row says the currency shown, or Off, once its setting is read and settled (a
  // first run saves prices on a moment after it opens); its value cell keeps its room meanwhile.
  const prices = useRates().data?.settings;
  const currencyValue =
    !prices || !pricesSettled(prices, launch.network) ? "" : prices.enabled && prices.disclosed && prices.currency ? prices.currency : t("settings.currency.off");
  // Tools is a list under Advanced: a sub-page of its own over Advanced's, so Back from it is Advanced;
  // when Advanced would hold Tools alone, Tools is on the hub and Back from it is the hub.
  const toolsAlone = !(masternodes.shown && !masternodes.own) && !walletConnect;
  const level = section === "tools" ? (toolsAlone ? null : "advanced") : section;
  const levelTitle = level === "settings" ? t("routes.settings") : level === "advanced" ? t("shell.mobile.more.advanced") : level === "spend" ? t("routes.explore") : t("shell.mobile.more.help");
  useSubPage(level !== null, levelTitle, () => setOpenSection(null));
  useSubPage(section === "tools", t("routes.tools"), () => setOpenSection(toolsAlone ? null : "advanced"));
  const restoreOnly = useRestoredGate() === true;
  const masternodesOff = useUi((s) => s.prefs.masternodesItem === "off");
  const coinJoinAsked = useCoinJoinAsked(wallet?.walletId);
  // A link that failed to open is about the list it was tapped in.
  useEffect(() => opener.clear(), [opener, section]);
  // A list's pages come back to the list: a page opened from it leaves it open under the page.
  const open = (s: Section) => () => {
    device.haptic("selection");
    setQuery("");
    setOpenSection(s);
  };

  const settingsRows: Row[] = SETTINGS_TABS.filter((tab) => tab !== "coinjoin" || coinJoinAsked).map((tab) => ({
    id: `settings-${tab}`,
    title: t(`settings.tabs.${tab}`),
    ...(tab === "currency" ? { value: currencyValue, valueRoom: [t("settings.currency.off"), ...WIDEST_CODES] } : { about: t(`shell.mobile.more.hints.${tab}`) }),
    ...SETTINGS_ICONS[tab],
    run: () => navigate("settings", { settingsTab: tab }),
  }));
  const toolsRows: Row[] = TOOLS_TABS.map((tab) => ({
    id: `tools-${tab}`,
    title: t(`tools.tabs.${tab}`),
    about: t(`shell.mobile.more.hints.${tab}`),
    icon: TOOLS_ICONS[tab],
    tone: "gray",
    run: () => navigate("tools", { toolsTab: tab }),
  }));
  const helpRows: Row[] = [
    { id: "help-contact", title: t("settings.about.support.open"), about: t("shell.mobile.more.hints.contact"), icon: ICONS.chat, tone: "blue", kind: "action", run: () => setSupport(true) },
    { id: "help-issues", title: t("settings.about.links.issueTracker"), hint: t("shell.mobile.more.hints.issues"), icon: ICONS.flag, tone: "orange", kind: "external", run: () => void opener.open("issues") },
    { id: "help-website", title: t("settings.about.links.website"), icon: ICONS.globe, tone: "blue", kind: "external", run: () => void opener.open("website") },
    { id: "help-sourceCode", title: t("settings.about.links.sourceCode"), icon: ICONS.code, tone: "gray", kind: "external", run: () => void opener.open("sourceCode") },
    {
      id: "help-version",
      title: t("settings.about.version"),
      value: versionWithCommit(launch.buildVersion),
      icon: ICONS.info,
      tone: "gray",
      kind: "action",
      run: () => void copyWithToast(fullBuild(launch.buildVersion)),
    },
  ];

  const swap: Row = { id: "swap", title: t("routes.swap"), about: t("shell.mobile.more.hints.swap"), icon: ICONS.swap, tone: "gray", run: () => navigate("swap") };
  // Spend & buy lists what the money sheet offers under Move money, by the same names, glyphs and order.
  const spendRows: Row[] = [
    { id: "explore-spend", title: t("explore.tabs.spend"), icon: "store", tone: "blue", run: () => openExplore("spend") },
    { id: "explore-atms", title: t("explore.tabs.atms"), icon: "atm", tone: "green", run: () => openExplore("atms") },
    { id: "explore-buy", title: t("explore.tabs.buy"), icon: "buyDash", tone: "blue", run: () => openExplore("buy") },
    swap,
  ];
  const masternodesRow: Row = { id: "masternodes", title: t("shell.mobile.more.masternodes"), about: t("shell.mobile.more.hints.masternodes"), icon: ICONS.masternodes, tone: "gray", badge: masternodes.badge, run: () => navigate("masternodes") };
  const coinJoin: Row = { id: "coinJoin", title: t("routes.coinJoin"), about: t("shell.mobile.more.hints.coinJoin"), icon: ICONS.coinJoin, tone: "deep", run: () => navigate("coinJoin") };
  const everyday: Row[] = [
    // Spend & buy holds Swap; a network without Spend & buy lists Swap here.
    ...(explore ? [{ id: "explore", title: t("routes.explore"), about: t("shell.mobile.more.hints.explore"), icon: ICONS.explore, tone: "orange" as const, section: true, run: open("spend") }] : [swap]),
    ...(coinJoinAsked ? [coinJoin] : []),
    // A wallet with its own masternode or voting key finds Masternodes and voting at the top, not under Advanced.
    ...(masternodes.own ? [masternodesRow] : []),
    { id: "settings-security", title: t("settings.tabs.security"), about: t("shell.mobile.more.hints.security"), ...SETTINGS_ICONS.security, run: () => navigate("settings", { settingsTab: "security" }) },
    { id: "settings", title: t("routes.settings"), about: t("shell.mobile.more.hints.settings"), icon: ICONS.settings, tone: "gray", section: true, run: open("settings") },
    { id: "help", title: t("shell.mobile.more.help"), about: t("shell.mobile.more.hints.help"), icon: ICONS.help, tone: "green", section: true, run: open("help") },
  ];
  const usernames: Row[] = [
    { id: "marketplace", title: t("routes.marketplace"), about: t("shell.mobile.more.hints.marketplace"), icon: ICONS.marketplace, tone: "green", run: () => navigate("marketplace") },
    // Only for a wallet holding a masternode's voting key: Masternodes ▸ Usernames, where it votes.
    ...(masternodes.voting
      ? [{ id: "usernameVoting", title: t("shell.mobile.more.usernameVoting"), about: t("shell.mobile.more.hints.usernameVoting"), icon: ICONS.usernameVoting, tone: "deep" as const, run: () => navigate("masternodes", { prefs: { ...ui.get().prefs, masternodesTab: "names" } }) }]
      : []),
  ];
  const status: Row[] = [
    ...(mixingOnly
      ? [{ id: "unlock", title: t("shell.status.unlockFully"), hint: t("shell.status.lock.unlockedMixingOnly"), icon: ICONS.lock, tone: "orange" as const, kind: "action" as const, run: () => ui.set({ dialog: "unlock" }) }]
      : []),
    { id: "sync", title: t("shell.mobile.more.sync"), value: syncText, icon: ICONS.sync, tone: "green", kind: "action", run: () => ui.set({ dialog: "sync" }) },
    ...(canLock ? [{ id: "lock", title: t("shell.mobile.more.lock"), icon: ICONS.lock, tone: "gray" as const, kind: "action" as const, run: onLock }] : []),
  ];
  const expert: Row[] = [
    ...(masternodes.shown && !masternodes.own ? [masternodesRow] : []),
    { id: "tools", title: t("routes.tools"), about: t("shell.mobile.more.hints.tools"), icon: ICONS.tools, tone: "gray", section: true, run: open("tools") },
    ...(walletConnect ? [{ id: "walletConnect", title: t("routes.walletConnect"), about: t("shell.mobile.more.hints.walletConnect"), icon: ICONS.walletConnect, run: () => navigate("walletConnect") }] : []),
  ];

  // Search reaches every destination, those in a list or under Advanced too, and a few the hub
  // leaves to the top bar (notifications, hiding balances) or to their feature's page.
  const searchable: { rows: Row[]; within?: string }[] = [
    {
      rows: [
        hasProfile(chip, joined)
          ? { id: "profile", title: t("routes.profile"), about: t("shell.mobile.more.profileOpen"), icon: ICONS.profile, run: () => navigate("profile") }
          : { id: "joinDashPay", title: t("routes.joinDashPay"), about: t("shell.mobile.more.profileJoin"), icon: ICONS.profile, run: () => navigate("joinDashPay") },
        ...usernames,
        ...everyday.filter((r) => !r.section),
        ...status,
        ...expert.filter((r) => !r.section),
        ...(explore ? spendRows : []),
        { id: "notifications", title: t("routes.notifications"), icon: ICONS.notifications, tone: "orange", run: () => navigate("notifications") },
        // What lives inside a page, found by its own name (the panels looked for these by name).
        { id: "find-xpub", title: t("settings.wallets.xpub"), about: t("shell.mobile.more.hints.xpub"), icon: "code", tone: "gray", run: () => navigate("settings", { settingsTab: "wallets" }) },
        // The wallet's masternode keys are findable unless Show Masternodes is Off (Auto may find no masternode yet).
        ...(masternodesOff
          ? []
          : [{ id: "find-mn-keys", title: t("masternodes.keys.open"), icon: "key" as const, tone: "gray" as const, kind: "action" as const, run: () => ui.set({ dialog: "mnKeys", mnKeysRole: null }) }]),
        ...(restoreOnly
          ? []
          : [{ id: "find-import-keys", title: t("settings.backups.importKeys"), about: t("shell.mobile.more.hints.importKeys"), icon: "fileIn" as const, tone: "gray" as const, run: () => navigate("settings", { settingsTab: "backups" }) }]),
        { id: "discreet", title: discreet ? t("shell.mobile.more.discreetOn") : t("shell.mobile.more.discreetOff"), icon: ICONS.eye, tone: "gray", kind: "action", run: () => ui.set({ discreet: !ui.get().discreet }) },
      ],
    },
    {
      within: t("routes.settings"),
      rows: [
        // CoinJoin's settings are found by their own name, below.
        ...settingsRows.filter((r) => r.id !== "settings-coinjoin"),
        coinJoinAsked
          ? { id: "settings-coinjoin", title: t("shell.mobile.more.coinJoinSettings"), about: t("shell.mobile.more.hints.coinjoin"), ...SETTINGS_ICONS.coinjoin, run: () => navigate("settings", { settingsTab: "coinjoin" }) }
          : { id: "find-coinjoin", title: t("routes.coinJoin"), about: `${t("shell.mobile.more.coinJoinSettings")} ${t("shell.mobile.more.hints.coinJoin")} ${t("shell.mobile.more.hints.coinjoin")}`, hint: t("settings.tabs.advanced"), ...SETTINGS_ICONS.coinjoin, run: openAdvancedAt("settings-coinjoin-open") },
        { id: "find-network", title: t("settings.general.network"), hint: t("settings.tabs.advanced"), ...SETTINGS_ICONS.advanced, run: openAdvancedAt("settings-network") },
        // How amounts look is Advanced's first card, found by its own name and its rows' names.
        { id: "find-amounts", title: t("settings.general.amounts"), hint: t("settings.tabs.advanced"), ...SETTINGS_ICONS.advanced, run: openAdvancedAt("settings-amounts") },
        { id: "find-unit", title: t("settings.general.unit"), hint: t("settings.tabs.advanced"), ...SETTINGS_ICONS.advanced, run: openAdvancedAt("settings-amounts") },
        { id: "find-decimals", title: t("settings.general.decimals"), hint: t("settings.tabs.advanced"), ...SETTINGS_ICONS.advanced, run: openAdvancedAt("settings-amounts") },
        // Connecting an app is Connected apps' own button, beside the apps it lists.
        ...(hasProfile(chip, joined)
          ? [{ id: "find-connect-app", title: t("dashpay.connect.entry.open"), hint: t("settings.tabs.advanced"), ...SETTINGS_ICONS.advanced, run: openAdvancedAt("connected-apps-card") }]
          : []),
      ],
    },
    { within: t("routes.tools"), rows: toolsRows },
    { within: t("shell.mobile.more.help"), rows: helpRows },
  ];
  const matches = q
    ? searchable.flatMap(({ rows, within }) =>
        rows
          .filter((r) => `${r.title} ${r.hint ?? ""} ${r.about ?? ""} ${within ?? ""}`.toLocaleLowerCase().includes(q))
          .map((r) => (within ? { ...r, hint: r.hint ? `${within} · ${r.hint}` : within } : r)),
      )
    : [];

  const advancedRow: Row = { id: "advanced", title: t("shell.mobile.more.advanced"), about: t("shell.mobile.more.hints.advancedGroup"), icon: "sliders", tone: "gray", section: true, badge: masternodes.shown && !masternodes.own ? masternodes.badge : 0, run: open("advanced") };

  return (
    <main className="page page-more" data-testid="page-more" data-section={section ?? undefined}>
      <div className="page-column">
        {opener.failed && (
          <p className="form-problem" role="alert" data-testid="more-link-failed">
            {opener.failed.url === null ? t("onboarding.error.generic") : <FailedLink url={opener.failed.url} />}
          </p>
        )}
        {section !== null ? (
          <div className="more-list" data-testid={`more-list-${section}`}>
            <Group id={section} rows={section === "settings" ? settingsRows : section === "tools" ? toolsRows : section === "advanced" ? expert : section === "spend" ? spendRows : helpRows} />
          </div>
        ) : (
          <>
            <header className="top-intro" data-testid="page-header">
              <h1 className="top-intro-title">{t("shell.mobile.more.title")}</h1>
            </header>
            <div className="more-search">
              <SearchField testId="more-search" label={t("shell.mobile.more.searchLabel")} placeholder={t("shell.mobile.more.search")} value={query} onChange={setQuery} />
            </div>
            {q ? (
              matches.length > 0 ? (
                <ul className="more-group" role="list" data-testid="more-results">
                  {matches.map((r) => (
                    <MoreRow key={r.id} row={r} />
                  ))}
                </ul>
              ) : (
                <p className="more-empty" data-testid="more-no-results">
                  {t("shell.mobile.more.noResults", { query: query.trim() })}
                </p>
              )
            ) : (
              <>
                {/* The profile is a card of its own: its avatar and name are not a list row's. */}
                <section className="more-section" data-testid="more-group-profile" aria-label={t("shell.mobile.more.dashpay")}>
                  <div className="more-group more-profile-group">
                    <ProfileCard wallet={wallet} chip={chip} joined={joined} />
                  </div>
                </section>
                <Group id="everyday" rows={[...usernames, ...everyday]} />
                <Group id="status" rows={status} />
                <Group id="advanced" rows={[toolsAlone ? expert[0] : advancedRow]} />
              </>
            )}
          </>
        )}
      </div>
      {support && <SupportSheet onClose={() => setSupport(false)} />}
    </main>
  );
}
