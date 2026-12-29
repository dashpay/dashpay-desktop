// Platform tokens of the wallet's identities: the wallet's token list with each
// token's proved balance, transfers, and first-class sends. Amounts
// arrive as decimal strings in the token's smallest unit; they are placed and grouped as text and
// BigInt, never as floating point.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { hasCode } from "../api/backend";
import { creditsToDuffs } from "../api/pending";
import type { Display } from "../format/display";
import type { TokenBalance, TokenInfo } from "../api/generated/types";
import { useBackend } from "../api/queries";
import { formatLocale, t } from "../i18n";
import { typedAmount } from "../format/typedAmount";

/** The engine's caps (tokens.rs `MAX_ADDED_TOKENS`, `MAX_TOKEN_TRANSFERS`). */
export const MAX_ADDED_TOKENS = 50;
export const MAX_TOKEN_TRANSFERS = 50;

const STALE_MS = 20_000;
const BASE58 = /^[1-9A-HJ-NP-Za-km-z]{32,44}$/;

/** Whether `text` (trimmed) can be a token ID: base58, the length of a 32-byte identifier. */
export function isTokenId(text: string): boolean {
  return BASE58.test(text.trim());
}

/** A token amount as typed, with "." for its point: balances stand beside the field in the language's own grouping, so
 * what could be such a group ("1.234" in German) is refused. */
export function typedTokens(text: string): string | null {
  const typed = typedAmount(text, amountSeparators().group === ".")?.trim() ?? "";
  return /^\d+(?:\.\d+)?$/.test(typed) ? typed : null;
}

export function tokenUnits(text: string, decimals: number): string | null {
  const typed = typedTokens(text);
  if (typed === null) return null;
  const [whole, places = ""] = typed.split(".");
  // Where points group, "1.2340" is how 1.234 is written: only there do zeros past the token's decimals count for nothing.
  const fraction = places.length > decimals && amountSeparators().group === "." ? places.replace(/0+$/, "").padEnd(decimals, "0") : places;
  if (fraction.length > decimals) return null;
  const units = BigInt(whole + fraction.padEnd(decimals, "0"));
  return units > 0n && units < 1n << 64n ? String(units) : null;
}

function separators(locale: string | undefined): { group: string; decimal: string } {
  const parts = new Intl.NumberFormat(locale).formatToParts(12345.6);
  return {
    group: parts.find((p) => p.type === "group")?.value ?? ",",
    decimal: parts.find((p) => p.type === "decimal")?.value ?? ".",
  };
}

/** The locale's thousands and decimal separators, as `formatTokenAmount` writes them. */
export function amountSeparators(locale: string | undefined = formatLocale(undefined)): { group: string; decimal: string } {
  return separators(locale);
}

/** `raw` (whole units of the token's smallest denomination, as text) with the point `decimals`
 * places from the right, the whole part grouped and trailing fractional zeros dropped. Text that
 * is not a whole number comes back unchanged. */
export function formatTokenAmount(raw: string, decimals: number, locale: string | undefined = formatLocale(undefined)): string {
  if (!/^\d+$/.test(raw)) return raw;
  const digits = BigInt(raw).toString();
  const places = Math.max(0, Math.floor(decimals));
  const padded = digits.padStart(places + 1, "0");
  const whole = padded.slice(0, padded.length - places);
  const fraction = padded.slice(padded.length - places).replace(/0+$/, "");
  const { group, decimal } = separators(locale);
  const grouped = whole.replace(/\B(?=(\d{3})+(?!\d))/g, group);
  return fraction ? `${grouped}${decimal}${fraction}` : grouped;
}

/** A token's name as shown: its contract's, or a generic one when the contract has none. */
export function tokenName(token: Pick<TokenInfo, "name">): string {
  return token.name.trim() || t("tokens.unnamed");
}

/** A row's name: its token's, or "Unknown token" when Platform has no readable token with its ID. */
export function rowName(row: TokenBalance): string {
  return row.token ? tokenName(row.token) : t("tokens.unknownToken");
}

/** A balance as shown: "Can't read" for an unreadable token, masked in Discreet Mode, "Not checked"
 * without a proved answer. */
export function balanceText(row: TokenBalance, discreet: boolean, masked: string): string {
  if (row.token === null) return t("tokens.unreadable");
  if (discreet) return masked;
  if (row.balance === null) return t("tokens.unknownBalance");
  return formatTokenAmount(row.balance, row.token.decimals);
}

/** Why the add sheet refuses `text` before asking Platform, or `null`. */
export function addProblem(text: string, rows: readonly TokenBalance[]): string | null {
  const id = text.trim();
  if (id === "") return null;
  if (!isTokenId(id)) return t("tokens.addSheet.problems.invalid");
  if (rows.some((r) => r.tokenId === id)) return t("tokens.addSheet.problems.already");
  if (rows.filter((r) => r.source === "added").length >= MAX_ADDED_TOKENS) return t("tokens.addSheet.problems.tooMany", { count: MAX_ADDED_TOKENS });
  return null;
}

/** What a failed add says: the engine refuses an unknown token, and one past the cap (a list read
 * before another window added tokens), with `invalid_argument`; a check with no answer within the
 * engine's bound (bounded_read.rs `READ_BUDGET`) is `platform.timeout`. */
export function addErrorText(e: unknown): string {
  if (hasCode(e, "platform.timeout")) return t("common.tookTooLong");
  if (!hasCode(e, "invalid_argument")) return t("tokens.addSheet.problems.failed");
  return e.message.includes("at most") ? t("tokens.addSheet.problems.tooMany", { count: MAX_ADDED_TOKENS }) : t("tokens.addSheet.problems.notFound");
}

export type SendSource = "identity" | "shielded";
export type SendProblem = "invalidAmount" | "tooLarge" | "insufficient" | "invalidRecipient" | "ownIdentity" | "longNote" | "unavailableSource";

const IDENTITY_ID = /^[1-9A-HJ-NP-Za-km-z]{32,44}$/;
const SHIELDED_ADDRESS = /^t?dash1[a-z0-9]{70,}$/i;
const MAX_NOTE_BYTES = 2048;
/** Platform's limit on one identity token transfer (`MAX_DISTRIBUTION_PARAM`). */
const MAX_IDENTITY_TRANSFER = (1n << 48n) - 1n;

/** Why the send form cannot go to review yet, or `null`. */
export function sendProblem(f: { source: SendSource; recipient: string; amount: string; note: string; token: TokenInfo; row: TokenBalance; identity: string | null }): SendProblem | null {
  if (f.source === "identity" ? f.identity === null : !f.token.hasShieldedPool) return "unavailableSource";
  if (!(f.source === "identity" ? IDENTITY_ID : SHIELDED_ADDRESS).test(f.recipient)) return "invalidRecipient";
  if (f.source === "identity" && f.recipient === f.identity) return "ownIdentity";
  const raw = tokenUnits(f.amount, f.token.decimals);
  if (raw === null) return "invalidAmount";
  if (f.source === "identity" && BigInt(raw) > MAX_IDENTITY_TRANSFER) return "tooLarge";
  // The Shielded balance already leaves out notes a pending spend holds (`shieldedReserved`).
  const available = BigInt((f.source === "shielded" ? f.row.shieldedBalance : f.row.balance) ?? "0");
  if (BigInt(raw) > available) return "insufficient";
  if (new TextEncoder().encode(f.note).length > MAX_NOTE_BYTES) return "longNote";
  return null;
}

/** A Platform fee shown in the user's Dash display unit, as the Shielded sheets show theirs. */
export function feeInDash(shown: Pick<Display, "withUnit" | "masked">, discreet: boolean): (credits: string) => string {
  return (credits) => (discreet ? shown.masked() : shown.withUnit(creditsToDuffs(credits)));
}

/** What a failed quote or send says. Engine detail text is never shown. */
export function sendErrorText(e: unknown, step: "quote" | "send"): string {
  if (hasCode(e, "platform.timeout")) return t("common.tookTooLong");
  if (hasCode(e, "shielded.spend_pending")) return t("tokens.detail.sendSheet.earlierPending");
  if (step === "quote") return t("tokens.detail.sendSheet.unavailable");
  if (hasCode(e, "platform.insufficient_credits")) return t("tokens.detail.sendSheet.lowIdentityBalance");
  if (hasCode(e, "platform.grant_exceeded")) return t("tokens.detail.sendSheet.feeChanged");
  return t("tokens.detail.sendSheet.failed");
}

/** A send that failed with a result the engine can't tell may still go through: it ends as pending,
 * and Confirm is not offered again. */
export const sendMayHaveGone = (e: unknown): boolean => hasCode(e, "platform.broadcast_unknown") || hasCode(e, "platform.will_be_sent");

export const tokenKeys = {
  all: (walletId: string) => ["tokens", walletId] as const,
  balances: (walletId: string, identity: string | null) => ["tokens", walletId, "balances", identity] as const,
  history: (walletId: string, identity: string | null, token: string) => ["tokens", walletId, "history", identity, token] as const,
};

export function useTokenBalances(walletId: string, identity: string | null) {
  const b = useBackend();
  return useQuery({
    queryKey: tokenKeys.balances(walletId, identity),
    queryFn: () => b.tokenBalances(walletId, identity),
    staleTime: STALE_MS,
    refetchInterval: STALE_MS,
  });
}

export function useTokenHistory(walletId: string, identity: string | null, token: string | null) {
  const b = useBackend();
  return useQuery({
    queryKey: tokenKeys.history(walletId, identity, token ?? ""),
    queryFn: () => b.tokenHistory(walletId, identity!, token!),
    enabled: identity !== null && token !== null,
    staleTime: STALE_MS,
  });
}

/** One add of a token: `addId` is its own id, which leaving it names (`useLeaveAdd`). */
export interface TokenAddRequest {
  token: string;
  addId: string;
}

export function useAddToken(walletId: string) {
  const b = useBackend();
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ token, addId }: TokenAddRequest) => b.tokenAdd(walletId, token.trim(), addId),
    onSuccess: () => client.invalidateQueries({ queryKey: tokenKeys.all(walletId) }),
  });
}

/** Leaves one add still checking: the engine drops that add before it writes (tokens.rs
 * `cancel_add_token`), so an answer after the sheet closed adds nothing, a token listed before stays,
 * and another add of the same token goes on. */
export function useLeaveAdd(walletId: string) {
  const b = useBackend();
  const client = useQueryClient();
  return ({ token, addId }: TokenAddRequest) =>
    void b.tokenAddCancel(walletId, token.trim(), addId).then(
      () => client.invalidateQueries({ queryKey: tokenKeys.all(walletId) }),
      () => undefined,
    );
}

export function useRemoveToken(walletId: string) {
  const b = useBackend();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (token: string) => b.tokenRemove(walletId, token),
    onSuccess: (_, token) => {
      // The balances may not be read again with no network: the row goes by itself.
      client.setQueriesData<TokenBalance[]>({ queryKey: [...tokenKeys.all(walletId), "balances"] }, (rows) => rows?.filter((r) => r.tokenId !== token || r.source !== "added"));
      void client.invalidateQueries({ queryKey: tokenKeys.all(walletId) });
    },
  });
}
