// The payment addresses an own profile publishes that are not this wallet's: reading them, putting the
// wallet's own back in one update, and remembering the ones the user chose to keep.

import { hasCode, type Backend } from "../api/backend";
import type { IdentitySummary, TipAddresses, TipChange, TipKindName } from "../api/generated/types";
import { t } from "../i18n";
import { namedElsewhere, type GrantModel } from "../tools/grant";

const KINDS: readonly TipKindName[] = ["core", "platform", "shielded"];

export interface UnownedAddresses {
  identity: string;
  username: string | null;
  addresses: TipAddresses;
}

/** What each identity publishes that isn't the wallet's; `unread` when one could not be read now. */
export interface UnownedRead {
  found: UnownedAddresses[];
  unread: boolean;
}

type ReadApi = Pick<Backend, "dashpayUnownedTipAddresses">;
type WriteApi = Pick<Backend, "dashpayPreviewTipAddress" | "grantRequest" | "dashpayReplaceTipAddresses">;

export const unownedKinds = (a: TipAddresses): TipKindName[] => KINDS.filter((kind) => a[kind] !== null);

/** The ones of the wallet's `identities` whose profile publishes an address that isn't the wallet's. One that
 * can't be read now keeps what the `last` read found, and hides nothing found for another. */
export async function readUnowned(
  b: ReadApi,
  walletId: string,
  identities: Pick<IdentitySummary, "identity" | "mainName">[],
  last?: UnownedRead,
): Promise<UnownedRead> {
  const read: UnownedRead = { found: [], unread: false };
  for (const { identity, mainName } of identities) {
    try {
      const addresses = await b.dashpayUnownedTipAddresses(walletId, identity);
      if (unownedKinds(addresses).length > 0) read.found.push({ identity, username: mainName, addresses });
    } catch {
      read.unread = true;
      read.found.push(...(last?.found.filter((u) => u.identity === identity) ?? []));
    }
  }
  return read;
}

const KEPT_KEY = "dashpay.addresses.kept";
const keptHere = new Set<string>();
const storageKey = (walletId: string, identity: string, address: string) => `${KEPT_KEY}:${walletId}:${identity}:${address}`;

function isKept(name: string): boolean {
  if (keptHere.has(name)) return true;
  try {
    return localStorage.getItem(name) === "1";
  } catch {
    return false;
  }
}

/** `u` without the addresses the user chose to keep; `null` when none is left. */
export function notKept(walletId: string, u: UnownedAddresses): UnownedAddresses | null {
  const addresses = { ...u.addresses };
  for (const kind of unownedKinds(addresses)) if (isKept(storageKey(walletId, u.identity, addresses[kind]!))) addresses[kind] = null;
  return unownedKinds(addresses).length > 0 ? { ...u, addresses } : null;
}

export function keep(walletId: string, u: UnownedAddresses): void {
  for (const kind of unownedKinds(u.addresses)) {
    const name = storageKey(walletId, u.identity, u.addresses[kind]!);
    keptHere.add(name);
    try {
      localStorage.setItem(name, "1");
    } catch {
      // This window still remembers it.
    }
  }
}

/** Publishes the wallet's own address in place of each one in `u`, in one profile update; `cancelled` when the PIN
 * or passphrase was not given, or `grants` was cancelled since the press. Where the wallet says every address of
 * a kind is handed out, that one is only taken off, so it receives nothing more; one that failed any other way
 * stays as it is, for the next try (`some`). With nothing to change, why. */
export async function putOwnBack(b: WriteApi, grants: GrantModel, walletId: string, u: UnownedAddresses): Promise<"cancelled" | "some" | "all"> {
  const since = grants.epoch;
  const { identity, addresses } = u;
  const kinds = unownedKinds(addresses);
  const own = await Promise.allSettled(kinds.map((kind) => b.dashpayPreviewTipAddress(walletId, identity, kind)));
  const changes: TipChange[] = kinds.flatMap((kind, i) => {
    const o = own[i];
    if (o.status === "rejected" && !hasCode(o.reason, "gap_limit")) return [];
    return [{ revision: addresses.revision, kind, address: o.status === "fulfilled" ? o.value : null }];
  });
  const failed = own.find((o) => o.status === "rejected");
  if (failed && changes.length === 0) throw failed.reason;
  const ask = await b.grantRequest(walletId, identity, { kind: "updateProfile" });
  const named = namedElsewhere({ head: t("components.pinStep.ownAddress"), tail: u.username ? `@${u.username}` : "" });
  const done = await grants.withGrant(
    { kind: "platformOp", ...ask },
    walletId,
    async (g) => {
      await b.dashpayReplaceTipAddresses(walletId, identity, changes, g.id);
      grants.revoke(g);
    },
    since,
    undefined,
    named,
  );
  if (done === null) return "cancelled";
  return changes.length < kinds.length ? "some" : "all";
}
