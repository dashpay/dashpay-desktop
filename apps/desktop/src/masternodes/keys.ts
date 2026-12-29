// Masternode keys (IOS-083, MG-10 §1.5, MG-00 D7): the keychain's keys per role, each matched to
// the known masternodes that carry it (D8: owner and voting by address, operator by either BLS
// form, platform node by node id; never "used"), and one secret revealed at a time behind a
// single-use `revealSecret` grant, through the lock screen's policy as Show Recovery Phrase does.

import type { Backend } from "../api/backend";
import type { MasternodeDetail, MasternodeKeyInfo, MasternodeKeyRoleName, RevealedMasternodeKey } from "../api/generated/types";
import { GrantRevealModel, type RevealApi } from "../onboarding/grantReveal";
import { isAppError } from "../api/backend";
import { failureText } from "../onboarding/model";
import { mnErrorText } from "./model";

export const KEY_ROLES: readonly MasternodeKeyRoleName[] = ["owner", "voting", "operator", "platform_node"];

/** Operator and platform node secrets go to the server that runs the node, so they copy; owner
 * and voting secrets never leave the wallet and refuse copying. */
export const canCopySecret = (role: MasternodeKeyRoleName) => role === "operator" || role === "platform_node";

/** Keys per page, for every role (MG-10 §1.5). */
export const KEYS_PAGE = 20;

/** A known masternode a key matched, as its row reads. */
export interface KeyMatch {
  proTxHash: string;
  name: string;
  service: string | null;
}

/** Base58Check addresses are case-sensitive; BLS keys and node ids are hex, of either case. */
const sameAddress = (a: string | null | undefined, b: string | null | undefined) => !!a && !!b && a === b;
const sameHex = (a: string | null | undefined, b: string | null | undefined) => !!a && !!b && a.toLowerCase() === b.toLowerCase();

/** The known masternodes whose registration or list entry carries `key` (D8). */
export function keyMatches(key: MasternodeKeyInfo, details: readonly MasternodeDetail[], name: (d: MasternodeDetail) => string): KeyMatch[] {
  return details
    .filter((d) => {
      switch (key.role) {
        case "owner":
          return sameAddress(key.address, d.registration?.ownerAddress);
        case "voting":
          // The live list wins: after a key change the registration record still names the old one.
          return sameAddress(key.address, d.list ? d.list.votingAddress : d.registration?.votingAddress);
        case "operator":
          return sameHex(key.publicKeyHex, d.list?.operatorPublicKey) || sameHex(key.legacyPublicKeyHex, d.list?.operatorPublicKey);
        case "platform_node":
          return sameHex(key.platformNodeId, d.list?.platformNodeId);
      }
    })
    .map((d) => ({ proTxHash: d.row.proTxHash, name: name(d), service: d.list?.service ?? d.row.service }));
}

/** A query's state, as `useQuery` reports it. */
export interface ReadState<T> {
  data: T | undefined;
  isError: boolean;
  isPending: boolean;
  isFetching: boolean;
}

export type MatchState = "checking" | "failed" | "done";

/** The known masternodes keys match against, and whether that is settled (D8). Matches come only
 * once every read has settled with success: a refresh in flight is "checking", and a failed one,
 * whose old data stays cached, is "failed". */
export function knownMatches<L, D>(list: ReadState<L>, details: readonly ReadState<D>[]): { details: D[]; state: MatchState } {
  const reads = [list, ...details];
  // A retry after a failure reads as checking until it settles (with cached data it keeps its error).
  if (reads.some((r) => r.isPending || r.isFetching)) return { details: [], state: "checking" };
  if (reads.some((r) => r.isError)) return { details: [], state: "failed" };
  return { details: details.map((d) => d.data!), state: "done" };
}

/** A keys call's error as a catalogued sentence: the masternodes table, else the shared one. */
export function keysErrorText(e: unknown): string {
  if (!isAppError(e)) return failureText(e);
  if (e.code.startsWith("masternodes.")) return mnErrorText(e);
  // The keychain's own vault codes read as the vault's.
  if (e.code === "masternode.grant_invalid") return failureText({ ...e, code: "vault.grant_invalid" });
  if (e.code === "masternode.vault_locked") return failureText({ ...e, code: "vault.locked" });
  return failureText(e);
}

/** The one keypair whose secret may show. Dropped on hide, on another keypair, and on dispose. */
export class KeyRevealModel extends GrantRevealModel<RevealedMasternodeKey> {
  constructor(
    api: RevealApi & Pick<Backend, "mnRevealKey">,
    walletId: string,
    readonly role: MasternodeKeyRoleName,
    readonly index: number,
  ) {
    super(api, walletId, (grant) => api.mnRevealKey(walletId, role, index, grant), keysErrorText);
  }
}
