// My Profile's view model (DASHPAY §4 `MyProfileViewModel`, `UsernameRequestStatusViewModel` and
// `CreditsViewModel`'s balance half; DP1-10): which state the page is in, the credits block with
// its warnings and its pending or stuck top-ups, the own contest's card, and the contest outcome
// rows. Plain TypeScript over the generated types; the top-up flow is topup.ts, the queries
// profileQueries.ts and the page screens/dashpay/MyProfile.tsx. Copy follows the mobile wallets
// (Android `strings-dashpay.xml`, the low-credit copy m4 item 44's), adapted (DP1-10 D-rows).

import { hasCode } from "../api/backend";
import { creditsToDuffsUp } from "../api/pending";
import type { ContestStatus, CostTable, CreditLevelName, DashPayEventInfo, DashPayEventPage, IdentitySummary, PendingTopUp, StuckTopUpFunding } from "../api/generated/types";
import { formatLocale, messageTable, t } from "../i18n";
import { homographSafe, INSTANT_COPY, instantOffer, nameDuringVote, temporaryForDisplay, VOTE_COPY, type InstantInputs } from "./instantOffer";
import { REG_COPY } from "./registration";
import { COPY, homeCard, leftOpen, namesState, openVotes, temporaryLine, votingLines, withTable, type CardModel, type ContestRef, type NamesState, type StatusInputs } from "./status";
import { initials } from "../contacts/model";

const pr = <K extends string>(prefix: string, keys: readonly K[]) => messageTable(prefix ? `dashpay.profile.${prefix}` : "dashpay.profile", keys);
const cr = <K extends string>(prefix: string, keys: readonly K[]) => messageTable(prefix ? `dashpay.credits.${prefix}` : "dashpay.credits", keys);
/** A username as the copy takes it: with its "@", one value, so it keeps its order in any direction. */
const at = (label: string) => `@${label}`;

export const PROFILE_COPY = withTable(
  pr("", [
    "loading",
    "noProfile",
    "editProfile",
    "edit",
    "share",
    "usernames",
    "identity",
    "copyIdentityId",
    "noUsername",
    "updating",
    "notLoaded",
    "chooseName",
    "addUsername",
    "marketplace",
    "primaryName",
    "setPrimary",
    "primaryNotOwned",
    "primaryFailed",
  ]),
  {
    /** Accessible button label naming which username becomes primary. */
    setPrimaryFor: (label: string) => t("dashpay.profile.setPrimaryFor", { username: at(label) }),
    /** The requested name while its vote runs and no other name is held (as the chip says it). */
    contested: (label: string) => t("dashpay.profile.contested", { username: at(label) }),
    credits: withTable(cr("", ["title", "tooltip", "tooltipLabel", "unknown", "unknownLine", "updating", "topUp", "toppingUp", "pendingFirst", "unseen", "showResult"]), {
      /** m3: the balance while the cost table, which turns it into Dash, is not read. */
      creditsOnly: (amount: string) => t("dashpay.credits.only", { amount }),
      /** A count, or the mask or "—" in its place. */
      estimate: (requests: number | string, updates: number | string) =>
        t("dashpay.credits.estimate", {
          requests: typeof requests === "number" ? t("dashpay.credits.contactRequests", { count: requests }) : t("dashpay.credits.contactRequestsHidden", { n: requests }),
          updates: typeof updates === "number" ? t("dashpay.credits.profileUpdates", { count: updates }) : t("dashpay.credits.profileUpdatesHidden", { n: updates }),
        }),
      low: cr("low", ["title", "text"]),
      empty: cr("empty", ["title", "text"]),
    }),
    pending: withTable(pr("pending", ["unproved", "proved", "unknown", "finish", "arrived"]), {
      title: (amount: string) => t("dashpay.profile.pending.title", { amount }),
    }),
    stuck: withTable(pr("stuck", ["willBeSent", "text"]), {
      get maybeSent() {
        return COPY.repair.unknown;
      },
      get action() {
        return COPY.repair.action;
      },
    }),
    request: withTable(pr("request", ["instantLine", "readFailed", "retry", "votingLink", "votesFor", "others", "block", "abstain"]), {
      title: (label: string) => COPY.voting.title(label),
      temporary: (name: string) => COPY.voting.temporary(name),
      get instant() {
        return REG_COPY.name.instantTitle;
      },
      won: withTable(pr("request.won", ["text"]), { title: (label: string) => t("dashpay.profile.request.won.title", { username: at(label) }) }),
      lost: (label: string) => t("dashpay.profile.request.lost", { username: at(label) }),
      lostNoWinner: (label: string) => t("dashpay.profile.request.lostNoWinner", { username: at(label) }),
      locked: withTable(pr("request.locked", ["text"]), { title: (label: string) => t("dashpay.profile.request.locked.title", { username: at(label) }) }),
      /** `votes`: `null` when unknown. */
      othersValue: (k: number, votes: number | null) =>
        votes === null ? t("dashpay.profile.request.othersUnknown", { others: k }) : t("dashpay.profile.request.othersValue", { others: k, count: votes }),
    }),
    settings: {
      get title() {
        return t("settings.dashpay.title");
      },
      get joined() {
        return t("settings.dashpay.joined");
      },
      get notJoined() {
        return t("settings.dashpay.notJoined");
      },
      get profile() {
        return t("settings.dashpay.profile");
      },
      get join() {
        return t("settings.dashpay.join");
      },
    },
    outcomes: withTable(pr("outcomes", ["title"]), {
      won: (label: string) => t("dashpay.profile.outcomes.won", { username: at(label) }),
      lost: (label: string) => t("dashpay.profile.outcomes.lost", { username: at(label) }),
      locked: (label: string) => t("dashpay.profile.outcomes.locked", { username: at(label) }),
    }),
  },
);

/** The page's state (P1–P6); `data-state` on `profile-body`. */
export type PageModel =
  | { kind: "loading" }
  /** P2, P3: DP1-08's card for the state (D2); `noProfile` says the heading over it. */
  | { kind: "card"; card: CardModel; noProfile: boolean }
  /** P4–P6: the main identity's page; `contests` are the votes that run on its names. */
  | { kind: "ready"; main: IdentitySummary; contests: ContestRef[] };

export function pageModel(i: StatusInputs): PageModel {
  if (i.statusError) return { kind: "card", card: homeCard(i)!, noProfile: false };
  const s = i.status;
  if (s && (s.kind === "ready" || s.kind === "contestPending")) {
    if (!i.main) return { kind: "loading" };
    return { kind: "ready", main: i.main, contests: openVotes(s) };
  }
  const c = s ? homeCard(i) : null;
  return c ? { kind: "card", card: c, noProfile: s?.kind !== "startupIncomplete" } : { kind: "loading" };
}

/** The header (D4): the display name, else the username; @name or what the names state says
 * (the contested label while its vote runs and the identity holds no name). */
export interface HeaderModel {
  title: string;
  /** "@name", or the names state's text. */
  username: string;
  names: NamesState;
  message: string | null;
  /** The initials avatar's letters. */
  initials: string;
  /** The engine gives a `dashpay://user` link: a main name, and names neither updating nor unchecked. */
  shareable: boolean;
}

export function headerModel(main: IdentitySummary, contest: string | null = null): HeaderModel {
  const names = namesState(main);
  const none = contest === null ? PROFILE_COPY.noUsername : PROFILE_COPY.contested(contest);
  const username = names === "named" ? `@${main.mainName}` : names === "none" ? none : names === "unknown" ? PROFILE_COPY.notLoaded : PROFILE_COPY.updating;
  const display = main.profile?.displayName?.trim() || null;
  const title = display ?? (main.mainName || username);
  const letters = initials(display ?? main.mainName ?? "");
  const shareable = names === "named" && !main.namesUpdating && main.namesCheck === null;
  return { title, username, names, message: main.profile?.publicMessage?.trim() || null, initials: letters, shareable };
}

/** Add username shows only for an identity that already owns at least one username. */
export function canAddUsername(main: Pick<IdentitySummary, "names">): boolean {
  return main.names.length > 0;
}

/** Why switching the primary username failed. */
export function primaryErrorText(e: unknown): string {
  return hasCode(e, "invalid_argument") ? PROFILE_COPY.primaryNotOwned : PROFILE_COPY.primaryFailed;
}

/** Credits as duffs (D6): what they would buy back, rounded down. */
export const creditsToDuffs = (credits: string | bigint, costs: Pick<CostTable, "creditsPerDuff">) => Number(BigInt(credits) / BigInt(costs.creditsPerDuff));

/** A Platform amount in the wallet's configured display unit. */
export const platformAmount = (credits: string | bigint, amount: (duffs: number) => string) =>
  amount(creditsToDuffsUp(credits));

/** Android's `buy_credits_estimated_items` (D6): how many contact requests and profile updates
 * `credits` pay for. */
export function estimateText(credits: string | bigint, costs: CostTable): string {
  const c = BigInt(credits);
  const n = (cost: string) => (BigInt(cost) > 0n ? Number(c / BigInt(cost)) : "—");
  return PROFILE_COPY.credits.estimate(n(costs.contactRequest), n(costs.profileUpdate));
}

export interface PendingRow {
  txid: string;
  title: string;
  line: string;
  /** "Credits arrived" (`resolve_top_up`): a proved lock only (D15). */
  arrived: boolean;
}

export interface StuckRow {
  step: string;
  title: string;
  text: string;
}

export interface CreditsModel {
  /** `data-level`: the engine's level, `unknown` while the balance is. */
  level: CreditLevelName | "unknown";
  /** The balance in Dash (in credits while the cost table is not read), masked in discreet mode
   * (D7); `null` while unknown. */
  figure: string | null;
  estimate: string | null;
  /** C5: the balance may be behind (D9). */
  updating: boolean;
  warning: { title: string; text: string } | null;
  pending: PendingRow[];
  stuck: StuckRow[];
  topUp: { disabled: boolean; reason: string | null; primary: boolean };
  /** D14, D31: the sheet holds a result for this identity not yet seen. */
  unseen: boolean;
}

export interface CreditsInputs {
  costs: CostTable | undefined;
  /** The wallet's pending top-ups and stuck fundings; the identity's are picked out. */
  pending: PendingTopUp[];
  stuck: StuckTopUpFunding[];
  /** This wallet's top-up runs now (D14). */
  toppingUp: boolean;
  /** The flow holds a result for this identity that came while the sheet was hidden (D14, D31). */
  unseen: boolean;
  /** Locks a call answered `consumptionUnknown` this session (D15). */
  answeredUnknown: ReadonlySet<string>;
  amount: (duffs: number) => string;
  /** The balance's own figure, a detail: the whole amount (`exact`), one tap from the profile row's short one. */
  figure: (duffs: number) => string;
  /** The display's mask for a hidden amount. */
  masked: string;
  discreet: boolean;
  /** The wallet's keys are not on this device: no top-up can be signed. */
  keyless?: boolean;
}

/** A row of the wallet that belongs to `main`: by its identity id, else by its index. */
const ofIdentity = (main: IdentitySummary) => (r: { identity: string | null; identityIndex: number }) =>
  r.identity === main.identity || (r.identity === null && r.identityIndex === main.index);

/** A pending lock or a stuck funding of `main` refuses its next top-up (m4 §2.8): Top up waits. */
export const holdsTopUp = (main: IdentitySummary, pending: PendingTopUp[], stuck: StuckTopUpFunding[]) =>
  pending.some(ofIdentity(main)) || stuck.some(ofIdentity(main));

/** A credit balance as shown (D29, D30): the amount once the cost table is read, raw credits until then; masked only in Discreet Mode. */
export function creditBalance(credits: string, costs: CostTable | undefined, discreet: boolean, amount: (duffs: number) => string, masked: string): string {
  if (discreet) return masked;
  return costs ? amount(creditsToDuffs(credits, costs)) : platformAmount(credits, amount);
}

/** The stuck top-ups as they were read. After a read that failed, none counts as still running. */
export const stuckAsRead = ({ data = [], isError }: { data?: StuckTopUpFunding[]; isError: boolean }) =>
  isError ? data.map((s) => ({ ...s, workedOn: null, running: false })) : data;

/** Its top-up still runs and has no lock yet: nobody can say what becomes of it, and there is nothing to repair. */
export const isPreparing = (s: StuckTopUpFunding) => s.running && s.workedOn === null;

/** The credits block (C1–C8). */
export function creditsModel(main: IdentitySummary, i: CreditsInputs): CreditsModel {
  const known = main.balance !== null;
  const level = main.creditLevel ?? (known ? "ok" : "unknown");
  let figure: string | null = null;
  let estimate: string | null = null;
  if (main.balance !== null) {
    figure = creditBalance(main.balance, i.costs, i.discreet, i.figure, i.masked);
    if (i.costs) estimate = i.discreet ? PROFILE_COPY.credits.estimate(i.masked, i.masked) : estimateText(main.balance, i.costs);
  }
  const warning = level === "low" ? PROFILE_COPY.credits.low : level === "empty" ? PROFILE_COPY.credits.empty : null;
  const pending = i.pending
    .filter(ofIdentity(main))
    .map((p): PendingRow => {
      // Platform said the lock was used: the row's flag, or a call's answer this session (D15), until it proves otherwise.
      const unknown = p.proved && (p.consumptionUnknown || (!p.provedUnused && i.answeredUnknown.has(p.txid)));
      return {
        txid: p.txid,
        title: PROFILE_COPY.pending.title(i.amount(p.duffs)),
        line: unknown ? PROFILE_COPY.pending.unknown : p.proved ? PROFILE_COPY.pending.proved : PROFILE_COPY.pending.unproved,
        arrived: unknown,
      };
    });
  const own = i.stuck.filter(ofIdentity(main));
  const preparing = own.some(isPreparing);
  const stuck = own
    .filter((s) => !isPreparing(s))
    .map((s): StuckRow => ({ step: s.step, title: s.state === "willBeSent" ? PROFILE_COPY.stuck.willBeSent : PROFILE_COPY.stuck.maybeSent, text: PROFILE_COPY.stuck.text }));
  // One whose own lock waits above, and whose top-up still runs, has nothing to repair.
  const waits = new Set(i.pending.filter(ofIdentity(main)).flatMap((p) => (p.proved ? [] : [p.txid])));
  const underWay = new Set(i.stuck.flatMap((s) => (s.workedOn !== null && waits.has(s.workedOn) ? [s.step] : [])));
  // A stuck funding or a pending lock refuses the next top-up (m4 §2.8): say so before Confirm.
  const reason = i.keyless ? t("home.keysFirst") : stuck.length > 0 ? stuck[0].title : pending.length > 0 ? PROFILE_COPY.credits.pendingFirst : i.toppingUp || preparing ? PROFILE_COPY.credits.toppingUp : null;
  return {
    level,
    figure,
    estimate,
    updating: known && main.balanceStale,
    warning,
    pending,
    stuck: stuck.filter((s) => !underWay.has(s.step)),
    topUp: { disabled: reason !== null, reason, primary: warning !== null },
    unseen: i.unseen,
  };
}

// ---------------------------------------------------------------------------------------------
// The request card (R1–R6)

export interface TallyRow {
  label: string;
  value: string;
}

export interface RequestModel {
  /** `data-state`: `open` while the vote runs, else its result. */
  state: "open" | "won" | "lost" | "locked";
  title: string;
  lines: string[];
  /** D11; `null` when the votes are not known (unread or failed). */
  tally: TallyRow[] | null;
  /** The temporary name while the vote runs (DASHPAY F5); `null`: none, offer an instant one. */
  temporary: string | null;
  /** Offer "Create instant username" (D13). */
  instant: boolean;
  /** The credits do not cover an instant username: Top up instead (D4 reversed). */
  short: boolean;
  /** The temporary name the registration could not register, with the credits for it: its line
   * and Try again (short of credits it is `null` and `short` offers Top up). */
  failed: string | null;
  /** R6: `contest_status` failed. */
  readFailed: boolean;
}

const votes = (n: number | null) => (n === null ? "—" : new Intl.NumberFormat(formatLocale(undefined)).format(n));

/** D11: the tally; the other contenders summed, as none of them owns a username yet. */
export function tallyRows(c: ContestStatus): TallyRow[] {
  const self = c.contenders.find((x) => x.isSelf);
  const others = c.contenders.filter((x) => !x.isSelf);
  const otherVotes = others.some((x) => x.votes === null) ? null : others.reduce((n, x) => n + (x.votes ?? 0), 0);
  const C = PROFILE_COPY.request;
  return [
    { label: C.votesFor, value: votes(self?.votes ?? null) },
    { label: C.others, value: C.othersValue(others.length, otherVotes) },
    { label: C.block, value: votes(c.lockVotes) },
    { label: C.abstain, value: votes(c.abstainVotes) },
  ];
}

/** The own contest's card while the status is `contestPending` (R1–R6). The name until
 * then is the main name when it differs from the label (as the Home card says it, DP1-08), else the
 * temporary one the contest reads; none while its names are being read. */
export function requestModel(
  label: string,
  endsAt: number | null,
  contest: ContestStatus | undefined,
  readFailed: boolean,
  main: IdentitySummary,
  date: (secs: number) => string,
  /** What the instant username's offer reads (D4 reversed); `undefined` offers nothing. */
  instant?: InstantInputs,
): RequestModel {
  const C = PROFILE_COPY.request;
  const read = contest && contest.label === label ? contest : undefined;
  const fromMain = !main.namesUpdating && main.mainName && main.mainName !== label ? main.mainName : null;
  const closed = { temporary: null, instant: false, short: false, failed: null, readFailed: false };
  switch (read?.state.kind) {
    case "won": {
      // The engine's proved result (a won state), never the tally; the instant name stays owned.
      // A name the user picked stays the main one, so the switch is said only once the engine names the winner.
      const switched = !main.namesUpdating && main.mainName !== null && homographSafe(main.mainName) === homographSafe(label);
      const kept = switched && instant?.offered ? temporaryForDisplay(read.temporaryName, instant) : null;
      return { ...closed, state: "won", title: C.won.title(label), lines: [kept ? VOTE_COPY.wonMain(label, kept) : C.won.text], tally: tallyRows(read) };
    }
    case "lost":
      return { ...closed, state: "lost", title: read.state.winner === null ? C.lostNoWinner(label) : C.lost(label), lines: [], tally: tallyRows(read) };
    case "locked":
      return { ...closed, state: "locked", title: C.locked.title(label), lines: [C.locked.text], tally: tallyRows(read) };
    default: {
      const end = read?.endsAt ?? endsAt;
      const temporary = nameDuringVote(fromMain, main.namesUpdating ? null : (read?.temporaryName ?? null), instant);
      const lines = votingLines(end, date, temporary && temporaryLine(temporary, label, instant?.asked));
      const offer = instantOffer(main, temporary, instant);
      if (offer?.kind === "failed") lines.push(INSTANT_COPY.failure(offer.label, leftOpen(end)));
      const short = offer?.kind === "short" || (offer?.kind === "failed" && offer.short);
      if (short) lines.push(VOTE_COPY.instantShort);
      return {
        state: "open",
        title: C.title(label),
        lines,
        tally: read ? tallyRows(read) : null,
        temporary,
        instant: offer?.kind === "create",
        short,
        failed: offer?.kind === "failed" && !offer.short ? offer.label : null,
        readFailed: readFailed && !read,
      };
    }
  }
}

// ---------------------------------------------------------------------------------------------
// Outcome rows (D12)

export interface OutcomeRow {
  id: number;
  text: string;
  /** UNIX seconds. */
  at: number;
}

/** How many outcome rows the page keeps (D12). */
const OUTCOME_ROWS = 3;

/** The newest contest outcomes on the bell's first page (D12). */
export function outcomeRows(page: DashPayEventPage | undefined): OutcomeRow[] {
  if (!page) return [];
  const text = (e: DashPayEventInfo): string | null => {
    const label = e.reference ?? "";
    switch (e.kind) {
      case "contestWon":
        return PROFILE_COPY.outcomes.won(label);
      case "contestLost":
        return PROFILE_COPY.outcomes.lost(label);
      case "contestLocked":
        return PROFILE_COPY.outcomes.locked(label);
      default:
        return null;
    }
  };
  return [...page.new, ...page.earlier]
    .sort((a, b) => b.at - a.at || b.id - a.id)
    .flatMap((e) => {
      const t = text(e);
      return t === null ? [] : [{ id: e.id, text: t, at: e.at }];
    })
    .slice(0, OUTCOME_ROWS);
}
