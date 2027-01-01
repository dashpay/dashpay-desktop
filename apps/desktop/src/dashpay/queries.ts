// The DashPay status surfaces' reads (DP1-08). Keys sit under `["dashpay", …]`, so every
// `Platform` signal re-reads them (events.ts); the status and the main identity are the shell's
// (`useDashPayShell`).

import { useEffect, useMemo, useRef, useSyncExternalStore } from "react";
import { notifyManager, onlineManager, replaceEqualDeep, useQuery, useQueryClient } from "@tanstack/react-query";
import { hasCode, type Backend } from "../api/backend";
import type { DashPayStatus, NameAvailability, NetworkInfo, RegistrationQuote, RegistrationStatus, ShieldedReadiness } from "../api/generated/types";
import { useDebounced } from "../app/useDebounced";
import { effectiveDashPayStatus, settleCreatedWallet } from "../app/createdWallet";
import { creditsToDuffs, creditsToDuffsUp } from "../api/pending";
import { keys, mainIdentityOf, mainSummaryOf, useBackend, useKeyless, useLockStatus, useShieldedStatus, useSyncStatus, useWallets } from "../api/queries";
import { WAITS_FOR_NETWORK } from "../api/queryDefaults";
import { usePlatformReach } from "../api/syncItems";
import { useUi } from "../app/ui";
import { marked, markedAs, useAskedAgain } from "../contacts/searchWait";
import { useDisplay } from "../format/display";
import { useModel } from "../onboarding/model";
import { isSyncing, syncPercent } from "../format/sync";
import { isPlatformRefusal, type PaySource, type PayWithInputs } from "./payWith";
import { nameAnswers, type nameRefusal } from "./nameAnswers";
import { AVAILABILITY_DEBOUNCE_MS, closedVoteLine, goneCode, isRunning, voteEntry, type GoneCode } from "./registration";
import { AvailabilityChecker, needsAvailability, suggest } from "./instantName";
import { canShowName, contestRow, voteLeft, needsTemporaryLookup, registrationOffered, rereadAfterSecond, rereadAtClose, rowSecond, shownName, temporaryOutcome, type AskedTemporary, type InstantInputs, type NamesRead } from "./instantOffer";
import { namesState, QUOTE_REQUEST, READINESS_FAILED, SHIELDED_NOT_OFFERED, type StatusInputs } from "./status";
import { identityRequest, invitationRequest, platformRequest, shieldedRequest, type RegistrationWizard } from "./wizard";
import { noteShieldedRegistrations, shieldedClosedReason } from "../shielded/flow";
import { shieldedSpendsOff } from "../shielded/spends";

export const dashpayKeys = {
  registrationsAll: ["dashpay", "registrations"] as const,
  registrations: (walletId: string) => ["dashpay", "registrations", walletId] as const,
  quote: (walletId: string) => ["dashpay", "quote", walletId] as const,
  /** DP1-09: the quote of one label, under `quote`, so a balance change re-reads it too. */
  labelQuote: (walletId: string, label: string, source: PaySource = "core", temporaryLabel: string | null = null) => {
    const key = source === "core" ? (["dashpay", "quote", walletId, label] as const) : (["dashpay", "quote", walletId, label, source] as const);
    // An instant username beside it is priced too (D4 reversed).
    return temporaryLabel === null ? key : ([...key, { temporaryLabel }] as const);
  },
  availability: (walletId: string, label: string) => ["dashpay", "availability", walletId, label] as const,
  nameCredits: (walletId: string, identity: string, label: string) => ["dashpay", "nameCredits", walletId, identity, label] as const,
  /** Pure and offline (`check_username`): no signal changes it, so it is not under `dashpay`. */
  usernameCheck: (label: string) => ["usernameCheck", label] as const,
  /** Tools ▸ Information's DashPay card (DP6-03); sync events re-read every wallet's (D6). */
  syncInfoAll: ["dashpay", "syncInfo"] as const,
  syncInfo: (walletId: string) => ["dashpay", "syncInfo", walletId] as const,
  /** DP5-03: a stashed invitation's status (`invitation_status`), and a claim's quote. */
  invitation: (linkId: string) => ["dashpay", "invitation", linkId] as const,
  claimQuote: (walletId: string, label: string, linkId: string, requestInviter: boolean, temporaryLabel: string | null = null) =>
    ["dashpay", "quote", walletId, label, "invitation", linkId, requestInviter, temporaryLabel] as const,
  /** C-funding F16: the Shielded balance's readiness to pay a registration, under `quote`; an
   * object where `labelQuote` has its label, so no username shares its key. */
  shieldedReadiness: (walletId: string) => ["dashpay", "quote", walletId, { funding: "shielded" }] as const,
  /** The identities read with the time it started, for what became of a temporary name. */
  namesRead: (walletId: string, temporaryLabel: string | null, second: number | null) => ["dashpay", "namesRead", walletId, temporaryLabel, second] as const,
  /** C-funding F19: the "Pay with" step's Platform quote of a plain name, keyed as the readiness. */
  platformSource: (walletId: string) => ["dashpay", "quote", walletId, { funding: "platform" }] as const,
};

/** DP1-09 D15: a running registration's `waiting` changes without a Platform signal, so its
 * rows are read again this often while one runs. */
export const REGISTRATION_POLL_MS = 5_000;

/** The wallet's registrations, read again while one runs (D15). */
export function useRegistrations(walletId: string, enabled = true) {
  const b = useBackend();
  return useQuery({
    queryKey: dashpayKeys.registrations(walletId),
    queryFn: async () => {
      const takenAt = Date.now();
      const rows = await b.registrations(walletId);
      noteShieldedRegistrations(walletId, rows, takenAt);
      return rows;
    },
    enabled,
    refetchInterval: (q) => (q.state.data?.some(isRunning) ? REGISTRATION_POLL_MS : false),
  });
}

const nameKey = (walletId: string, label: string, network: NetworkInfo) => JSON.stringify([network.dirName, walletId, label]);

/** The network's answer about a name, which says whether its vote takes anyone new: that depends on the time, so every
 * step that shows it reads it again, and it is kept only as long as a step has it. A failed lookup is "could not check":
 * the start decides (D3). Which answer counts is `NameAnswers`' to say. */
const availabilityRead = (b: Pick<Backend, "nameAvailability">, walletId: string, label: string, network: NetworkInfo) => ({
  queryKey: dashpayKeys.availability(walletId, label),
  queryFn: async (): Promise<NameAvailability> => {
    const asked = nameAnswers.ask();
    const answer = await b.nameAvailability(walletId, label).catch((e: unknown): NameAvailability => markedAs({ kind: "unknown" }, e));
    return nameAnswers.heard(nameKey(walletId, label, network), asked, answer);
  },
  staleTime: 0,
  gcTime: 0,
  // Each lookup that couldn't be read is one of its own, though they read alike (`marked`).
  structuralSharing: (last: unknown, next: unknown) => (unread(next as NameAvailability) ? next : replaceEqualDeep(last, next)),
});

/** An answer to a name that failed in part: the engine says so in it, and refuses nothing. */
const unread = (answer: NameAvailability) => voteEntry(answer, true) === "unchecked";

/** The lookup of a name, whose failure is marked (`marked`), a failure in part too. */
function useMarkedNames(walletId: string): Pick<Backend, "nameAvailability"> {
  const b = useBackend();
  const { now } = usePlatformReach(walletId);
  return { nameAvailability: (...of) => marked(() => b.nameAvailability(...of), now, unread) };
}

/** `availabilityRead` while `enabled`, read once more when the vote it tells of closes, and where it failed once the app is
 * ready or the network is back. The last answer stays while the
 * same name is read again. */
function useAvailability(walletId: string, label: string, network: NetworkInfo, enabled: boolean): NameAvailability | undefined {
  const { reach } = usePlatformReach(walletId);
  const { data, isFetching, refetch } = useQuery({ ...availabilityRead(useMarkedNames(walletId), walletId, label, network), enabled });
  useAskedAgain(enabled && !isFetching ? data : null, reach, () => refetch({ cancelRefetch: false }));
  const name = nameKey(walletId, label, network);
  const late = useRef(new Set<string>());
  useEffect(() => (enabled ? rereadAtClose(network.kind, name, data, () => void refetch(), late.current) : undefined), [enabled, network.kind, name, data, refetch]);
  const newest = () => nameAnswers.newest(name);
  useSyncExternalStore(nameAnswers.subscribe, newest, newest);
  return nameAnswers.shown(name, data);
}

/** Step 1's reads (F4): the offline checklist at once, the network's availability once the
 * typing settled and the label is valid. `pending` until the availability answers for the label
 * as typed now. `ask` reads it once more and answers when the step shows what it said. */
export function useNameChecks(walletId: string, label: string, network: NetworkInfo) {
  const client = useQueryClient();
  const settled = useDebounced(label, AVAILABILITY_DEBOUNCE_MS);
  const check = useUsernameCheck(label);
  const asks = settled === label && check.data?.valid === true;
  const availability = useAvailability(walletId, settled, network, asks);
  const names = useMarkedNames(walletId);
  const ask = async (): Promise<NameAvailability> => {
    const read = availabilityRead(names, walletId, label, network);
    await client.cancelQueries({ queryKey: read.queryKey, exact: true });
    const answer = await read.queryFn();
    client.setQueryData(read.queryKey, answer);
    await new Promise<void>((shown) => notifyManager.schedule(shown));
    return answer;
  };
  return { check: check.data, availability, pending: settled !== label || (asks && availability === undefined), ask };
}

/** The vote on `label`, for the steps after the name's, as the network says now: how long it still runs, as the name step
 * says it (`voteLeft`), and why nobody new gets the name any more (`goneCode`; `identity`: whose it may be). A name without
 * a vote is not asked about. `refusal`: a start was refused for it, so the last answer is old. */
export function useVote(walletId: string, label: string, network: NetworkInfo, identity: string | null = null, refusal: ReturnType<typeof nameRefusal> = null): { left: string | null; closed: GoneCode | null } {
  const client = useQueryClient();
  const contested = useUsernameCheck(label).data?.contested === true;
  const availability = useAvailability(walletId, label, network, contested);
  const key = nameKey(walletId, label, network);
  useEffect(() => {
    if (refusal !== null && nameAnswers.refused(key, refusal)) void client.invalidateQueries({ queryKey: dashpayKeys.availability(walletId, label) });
  }, [client, refusal, walletId, label, key]);
  return { left: voteLeft(network.kind, availability), closed: goneCode(availability, identity) };
}

/** The instant form's reads (D4 reversed): the offline checklist of `candidate` at once, its
 * availability only once it passed the rules, is not contested and is not `requested`, and the
 * typing settled; a stale answer is dropped. */
export function useInstantChecks(walletId: string, requested: string, candidate: string) {
  const b = useBackend();
  const check = useUsernameCheck(candidate).data;
  const { reach } = usePlatformReach(walletId);
  const names = useRef<Pick<Backend, "nameAvailability">>(b);
  names.current = useMarkedNames(walletId);
  const checker = useMemo(() => new AvailabilityChecker((label) => names.current.nameAvailability(walletId, label)), [walletId]);
  useModel(checker);
  useAskedAgain(checker.availability, reach, () => checker.again());
  useEffect(() => onlineManager.subscribe((online) => void (online && checker.availability !== undefined && unread(checker.availability) && checker.again())), [checker]);
  useEffect(() => () => checker.dispose(), [checker]);
  const eligible = needsAvailability(requested, check) ? candidate : null;
  useEffect(() => checker.set(eligible), [checker, eligible]);
  const current = eligible !== null && checker.label === eligible;
  return { check, availability: current ? checker.availability : undefined, pending: eligible !== null && (!current || checker.pending) };
}

/** The engine's offline checklist for `label` (`check_username`). */
export function useUsernameCheck(label: string) {
  const b = useBackend();
  return useQuery({ queryKey: dashpayKeys.usernameCheck(label), queryFn: () => b.checkUsername(label), enabled: label !== "", staleTime: Infinity });
}

/** D6: the credits a name for `identity` may cost (`grant_request(registerName)`), for step 2. */
export function useNameCredits(walletId: string, identity: string | null, label: string) {
  const b = useBackend();
  return useQuery({
    queryKey: dashpayKeys.nameCredits(walletId, identity ?? "", label),
    queryFn: () => b.grantRequest(walletId, identity!, { kind: "registerName", label }),
    enabled: identity !== null,
    retry: false,
  });
}

/** The least one address may give an identity create, in credits (dpp's `min_input_amount`). */
const MIN_INPUT_CREDITS = 100_000n;

/** What a name takes from the Platform balance, in duffs, by the refusal of one it cannot pay;
 * `null` when the refusal says no price. One short of less than an address may give names only what
 * the first address lacks (registration_platform.rs `register_inputs`). */
export function refusedPrice(e: unknown): number | null {
  if (!hasCode(e, "platform.insufficient_credits") || e.data?.kind !== "credits") return null;
  const { needed, available } = e.data;
  return BigInt(needed) - BigInt(available) > MIN_INPUT_CREDITS ? creditsToDuffsUp(needed) : null;
}

/** About what the voted name `label` costs, for the name step: the engine's own figure for the way
 * it is paid, in duffs; `undefined` until it answers, `null` where the wallet pays nothing (an
 * invitation), what pays is not chosen yet, or the read failed (also while it is read again). Its own read: Confirm still quotes what it asks the
 * user to approve. */
export function useVotePrice(wiz: RegistrationWizard, label: string, enabled: boolean): number | null | undefined {
  const b = useBackend();
  const { walletId, mode } = wiz;
  const identity = mode.kind === "credits" ? mode.identity : null;
  const asks = enabled && (identity !== null || (mode.kind === "core" && wiz.source !== null));
  const read = useQuery({
    queryKey: [...dashpayKeys.quote(walletId), label, { votePrice: identity ?? wiz.source }],
    queryFn: async () => {
      if (identity !== null) return creditsToDuffsUp((await b.grantRequest(walletId, identity, { kind: "registerName", label })).maxCredits);
      const quote = await b.registrationQuote(walletId, { ...wiz.request(), label }).catch((e) => {
        const price = refusedPrice(e);
        if (price === null) throw e;
        return price;
      });
      if (typeof quote === "number") return quote;
      if (quote.platform) return creditsToDuffsUp(quote.platform.debitCredits);
      if (quote.readiness) return quote.readiness.denomination === null ? null : creditsToDuffs(quote.readiness.denomination);
      return quote.lockDuffs;
    },
    enabled: asks,
    retry: false,
  });
  return asks ? (read.data === undefined && read.errorUpdateCount === 0 ? undefined : (read.data ?? null)) : null;
}

/** Step 2's quote for `label` and the instant username beside it, from the Dash wallet or the
 * Platform balance. */
export function useLabelQuote(wiz: RegistrationWizard) {
  const b = useBackend();
  const { walletId, mode, label, temporaryLabel } = wiz;
  const source = wiz.source ?? "core";
  const request = wiz.request();
  const key = dashpayKeys.labelQuote(walletId, label, source, temporaryLabel);
  return useQuery({
    queryKey: wiz.identityOnly ? identityQuoteKey(walletId, source) : mode.kind === "credits" ? [...key, { identity: mode.identity }] : key,
    queryFn: () => b.registrationQuote(walletId, request),
    enabled: mode.kind === "core" || request.funding.kind === "existingIdentity",
    retry: false,
  });
}

/** DP5-03 C4–C9: what the network says of the stashed invitation `linkId`. */
export function useInvitationStatus(linkId: string, enabled: boolean) {
  const b = useBackend();
  return useQuery({ queryKey: dashpayKeys.invitation(linkId), queryFn: () => b.invitationStatus(linkId), enabled, retry: false });
}

/** DP5-03 C11: the claim's quote for `label`: its grant is the start's (D9). */
export function useClaimQuote(walletId: string, label: string, linkId: string, requestInviter: boolean, temporaryLabel: string | null) {
  const b = useBackend();
  return useQuery({
    queryKey: dashpayKeys.claimQuote(walletId, label, linkId, requestInviter, temporaryLabel),
    queryFn: () => b.registrationQuote(walletId, invitationRequest(label, linkId, requestInviter, temporaryLabel)),
    retry: false,
  });
}

/** The registration a `registering` status names (S10–S14); `undefined` otherwise, while unread,
 * or when the read fails (the card then says only that a username is being created). */
export function useStatusRegistration(walletId: string | undefined, status: DashPayStatus | undefined) {
  const draft = status?.kind === "registering" ? status.draft : null;
  const rows = useRegistrations(walletId ?? "", !!walletId && draft !== null);
  return draft === null ? undefined : rows.data?.find((r) => r.draft === draft);
}

/** `takenAt`: when the quote was asked for (ms). */
export interface ReadinessRead {
  readiness: RegistrationQuote["readiness"];
  takenAt: number;
}

const READINESS_AGAIN_MS = 15_000;

export const shieldedReadinessKey = (walletId: string, identityOnly: boolean) => (identityOnly ? identityReadKey(walletId, "shielded") : dashpayKeys.shieldedReadiness(walletId));

/** The "Pay with" step's Shielded row (C-funding F16): the quote's readiness, for the label the
 * Join page quotes (the denomination covers a plain name; the engine ignores the request's). A
 * read that failed is `READINESS_FAILED`, unless an earlier one answered, and is made again while
 * the page is open: no event may come that asks for it. With spends from Shielded turned off, which
 * the engine refuses as it does an unanswered read, it is not offered. `null` while unread. */
export function useShieldedReadiness(walletId: string, enabled = true, identityOnly = false) {
  return useShieldedRead(walletId, enabled, identityOnly).readiness;
}

/** The same, with how its latest read went: an earlier answer is kept while a later read runs or
 * fails, and says nothing of what arrived since. */
export function useShieldedRead(walletId: string, enabled = true, identityOnly = false): { readiness: ShieldedReadiness | null; latest: "reading" | "read" | "failed" } {
  const b = useBackend();
  const read = useQuery({
    queryKey: shieldedReadinessKey(walletId, identityOnly),
    queryFn: () => {
      const takenAt = Date.now();
      return b.registrationQuote(walletId, identityOnly ? identityRequest("shielded") : shieldedRequest(QUOTE_REQUEST.label)).then(
        (quote): ReadinessRead => ({ readiness: quote.readiness, takenAt }),
        (e: unknown): ReadinessRead => {
          if (hasCode(e, "platform.feature_off")) return { readiness: SHIELDED_NOT_OFFERED, takenAt };
          throw e;
        },
      );
    },
    enabled,
    retry: false,
    refetchInterval: (q) => (q.state.status === "error" ? READINESS_AGAIN_MS : false),
  });
  const spendsOff = shieldedSpendsOff(useShieldedStatus(walletId, false, enabled).data);
  if (!enabled) return { readiness: null, latest: "read" };
  if (spendsOff) return { readiness: SHIELDED_NOT_OFFERED, latest: "read" };
  return {
    readiness: read.data === undefined && read.isFetched ? READINESS_FAILED : (read.data?.readiness ?? null),
    latest: read.isFetching ? "reading" : read.isError ? "failed" : "read",
  };
}

/** Whether the wallet's Shielded store stays closed this session (`shielded.store_closed`). */
export const useShieldedClosed = (walletId: string, enabled = true) => shieldedClosedReason(useShieldedStatus(walletId, false, enabled).error) !== null;

/** The "Pay with" step's Platform row (C-funding F19): a plain name's quote from the Platform
 * balance, or its refusal, which is the row's reason; `undefined` while unread. */
export function usePlatformSource(walletId: string, enabled = true, identityOnly = false) {
  const b = useBackend();
  const read = useQuery({
    queryKey: identityOnly ? identityReadKey(walletId, "platform") : dashpayKeys.platformSource(walletId),
    queryFn: () =>
      b.registrationQuote(walletId, identityOnly ? identityRequest("platform") : platformRequest(QUOTE_REQUEST.label)).then(
        (quote): PlatformAnswer => ({ quote }),
        (error: unknown): PlatformAnswer => {
          if (isPlatformRefusal(error)) return { error };
          throw error;
        },
      ),
    enabled,
    retry: false,
  });
  return enabled ? platformSourceOf(read) : undefined;
}

type PlatformAnswer = NonNullable<PayWithInputs["platform"]>;

/** The row's read. A refusal is an answer, so reading again keeps it; a read that failed keeps the
 * last answer, and is an error of its own only with none. */
export const platformSourceOf = (q: { data: PlatformAnswer | undefined; isFetched: boolean; error: unknown }): PayWithInputs["platform"] =>
  q.data ?? (q.isFetched ? { error: q.error } : undefined);

/** D6: the quote of a non-contested username for this wallet: its total is what one costs, its
 * `availableDuffs` what the funding can spend now (DP1-09 D5); `undefined` while unread or when
 * the quote fails (J7). */
export function useUsernameQuote(walletId: string, enabled: boolean, identityOnly = false) {
  return useUsernameQuoteRead(walletId, enabled, identityOnly).data;
}

/** The same read, with whether it was refused. */
export function useUsernameQuoteRead(walletId: string, enabled: boolean, identityOnly = false) {
  const b = useBackend();
  return useQuery({
    queryKey: identityOnly ? identityQuoteKey(walletId, "core") : dashpayKeys.quote(walletId),
    queryFn: () => b.registrationQuote(walletId, identityOnly ? identityRequest("core") : QUOTE_REQUEST),
    enabled,
    retry: false,
  });
}

const identityQuoteKey = (walletId: string, source: PaySource) => [...dashpayKeys.quote(walletId), { identityOnly: true, source }] as const;
/** The source step's reads of the same quotes: they hold a refusal as an answer, not the quote alone. */
const identityReadKey = (walletId: string, source: PaySource) => [...identityQuoteKey(walletId, source), "read"] as const;

/** The names read for `row`'s temporary name: the identities with when the read started, and
 * DPNS's current answer before showing a temporary name or offering a retry. Keyed by the row's second,
 * so the row reaching its contest reads afresh: a read from before says nothing. */
export function namesReadQuery(b: Backend, walletId: string, row: RegistrationStatus | undefined) {
  const temporaryLabel = row?.temporaryLabel ?? null;
  return {
    queryKey: dashpayKeys.namesRead(walletId, temporaryLabel, rowSecond(row)),
    queryFn: async (): Promise<NamesRead> => {
      const read: NamesRead = { startedAt: Date.now(), identities: await b.identities(walletId) };
      if (temporaryLabel === null || !needsTemporaryLookup(row, read)) return read;
      const unknown: NameAvailability = { kind: "unknown" };
      return { ...read, temporary: await b.nameAvailability(walletId, temporaryLabel).catch(() => unknown) };
    },
    enabled: temporaryLabel !== null,
    retry: false,
    ...WAITS_FOR_NETWORK,
    refetchOnMount: row?.phase === "contested" || row?.phase === "done" ? ("always" as const) : undefined,
  };
}

/** A failed read says nothing, not even what an earlier one said. */
export const answeredRead = (read: { isError: boolean; data?: NamesRead }): NamesRead | undefined => (read.isError ? undefined : read.data);

/** The identities as one read answered, with when it started: a failed read says nothing. */
export function useNamesRead(walletId: string, row: RegistrationStatus | undefined): NamesRead | undefined {
  const b = useBackend();
  const read = useQuery(namesReadQuery(b, walletId, row));
  const second = rowSecond(row);
  const startedAt = read.data?.startedAt;
  const { refetch } = read;
  useEffect(() => rereadAfterSecond(second, startedAt, () => void refetch()), [second, startedAt, refetch]);
  return read.isFetching ? undefined : answeredRead(read);
}

/** What the voting card and the request's details offer while the wallet's own contest is open
 * (D4 reversed): the Join page's gate, a plain name's credits, and the temporary name its
 * registration asked for. `undefined` with no open contest. */
export function useInstantInputs(walletId: string, status: DashPayStatus | undefined): InstantInputs | undefined {
  const contest = contestOf(status);
  const wallets = useWallets();
  const { rows, row, outcome, asked } = useAskedTemporary(walletId, contest);
  // The credits matter only while the card may offer a name: a new instant username, or the
  // registration's temporary name again.
  const label = row?.temporaryLabel ?? (contest ? suggest(contest.label) : "");
  const mayOffer = contest !== null && rows !== undefined && (row === undefined || outcome === "failed");
  const credits = useNameCredits(walletId, mayOffer ? contest.identity : null, label);
  if (!contest) return undefined;
  const wallet = wallets.data?.find((w) => w.walletId === walletId);
  return {
    offered: registrationOffered(wallet),
    nameCredits: credits.data?.maxCredits ?? null,
    asked,
  };
}

type Contest = Extract<DashPayStatus, { kind: "contestPending" }>;

const contestOf = (status: DashPayStatus | undefined): Contest | null => (status?.kind === "contestPending" ? status : null);

/** The open contest's registration row, and the temporary name it asked for with what became of it
 * (`InstantInputs.asked`). */
function useAskedTemporary(walletId: string, contest: Contest | null) {
  const rows = useRegistrations(walletId, contest !== null).data;
  const row = contest ? contestRow(rows, contest.identity, contest.label) : undefined;
  const read = useNamesRead(walletId, row);
  const outcome = temporaryOutcome(row, read);
  const asked: AskedTemporary | null | undefined = rows === undefined ? undefined : row?.temporaryLabel ? {
    label: row.temporaryLabel,
    outcome,
    recorded: row.temporaryNameOutcome !== undefined,
  } : null;
  return { rows, row, outcome, asked };
}

/** `walletId`'s main identity name `name` as My Profile shows it (`useStatusInputs`); `null`
 * reads nothing and shows `name`. */
export function useShownMainName(walletId: string | null, name: string | null): string | null {
  const b = useBackend();
  const status = useQuery({ queryKey: keys.dashpayStatus(walletId ?? ""), queryFn: () => b.dashpayStatus(walletId!), enabled: walletId !== null });
  const contest = walletId === null ? null : contestOf(status.data);
  const { asked } = useAskedTemporary(walletId ?? "", contest);
  return shownName(name, contest ? { asked } : undefined);
}

/** Everything the Home card and the Join page derive from (`homeCard`, `joinModel`), under the
 * shell's keys, so these reads share its cache. `retry` reads the status again (S2). */
export function useStatusInputs(walletId: string, network: NetworkInfo): { inputs: StatusInputs; retry: () => void } {
  const b = useBackend();
  const status = useQuery({ queryKey: keys.dashpayStatus(walletId), queryFn: () => b.dashpayStatus(walletId) });
  const sync = useSyncStatus().data;
  const syncing = !!sync && isSyncing(sync);
  useEffect(() => settleCreatedWallet(walletId, status.data), [walletId, status.data]);
  const effective = effectiveDashPayStatus(walletId, status.data, sync);
  const main = mainIdentityOf(effective);
  const identities = useQuery({ queryKey: keys.identities(walletId), queryFn: () => b.identities(walletId), enabled: main !== null });
  const registration = useStatusRegistration(walletId, effective);
  const instant = useInstantInputs(walletId, effective);
  const lock = useLockStatus().data;
  const keyless = useKeyless(walletId);
  const display = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  const summary = mainSummaryOf(identities, main);
  const shown = summary && instant ? {
    ...summary,
    mainName: shownName(summary.mainName, instant),
    names: summary.names.filter((name) => canShowName(name, instant)),
  } : summary;
  // Only an identity without a username asks why: any other's Home reads no more than it shows.
  const nameless = effective?.kind === "ready" && namesState(shown) === "none";
  const rows = useRegistrations(walletId, nameless);
  return {
    inputs: {
      status: effective,
      // A refetch that failed is an error too: the answer cached before it may be wrong now (D24).
      statusError: status.isError,
      main: shown,
      mainUnread: main !== null && identities.data === undefined && !identities.isError,
      mainFailed: main !== null && identities.isError,
      registration,
      lock: lock?.state,
      deviceUnlocked: lock?.deviceUnlocked,
      syncing,
      syncPercent: syncing ? syncPercent(sync) : null,
      networkStopped: !sync?.running,
      date: (secs) => new Date(secs * 1000).toLocaleDateString(b.locale, { year: "numeric", month: "short", day: "numeric" }),
      display,
      amount: (duffs) => `${display.exact(duffs)} ${display.name}`,
      discreet,
      closedVote: nameless ? closedVoteLine(rows.data, main) : null,
      closedVoteUnread: nameless && !rows.isFetched,
      instant,
      keyless,
    },
    retry: () => void status.refetch(),
  };
}
