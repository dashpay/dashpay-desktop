// Settings ▸ Advanced ▸ Identities (DP6-01, IOS-071): the wallet's identities with the main one
// marked, each identity's keys, Refresh and Refresh all, Find my identities, and the read-only
// look-up of any identity by id or username. Pure view models plus `IdentitiesModel`, which runs
// one action at a time (design note "UI").

import { createElement, type ReactNode } from "react";
import { hasCode, isAppError, type Backend } from "../api/backend";
import type { FoundIdentity, IdentityKeyInfo, IdentityRefresh, IdentitySummary, KeyPurposeName, KeyTypeName, SecurityLevelName } from "../api/generated/types";
import { messageTable, t } from "../i18n";
import { Model } from "../onboarding/model";
import { GrantModel, nothingReviewed } from "../tools/grant";
import { headerModel } from "./profile";
import { withTable } from "./status";

const id = <K extends string>(prefix: string, keys: readonly K[]) => messageTable(prefix ? `settings.identities.${prefix}` : "settings.identities", keys);

export const IDENTITIES_COPY = withTable(
  id("", [
    "title",
    "loading",
    "readFailed",
    "tryAgain",
    "none",
    "main",
    "setMain",
    "keys",
    "refresh",
    "refreshAll",
    "findMine",
    "lookUp",
    "unknown",
    "updating",
    "unverified",
    "refreshedOne",
    "foundNone",
    "mainSet",
    "boundDashPay",
  ]),
  {
    index: (n: number) => t("settings.identities.index", { index: String(n) }),
    refreshed: (n: number) => t("settings.identities.refreshed", { count: n }),
    found: (n: number) => t("settings.identities.found", { count: n }),
    detail: id("detail", ["title", "identity", "index", "revision", "usernames", "mainName", "setMainName", "notOwned", "keys", "noKeys", "loading", "close"]),
    table: id("table", ["id", "purpose", "level", "type", "status", "bound"]),
    status: id("status", ["enabled", "disabled", "readOnly"]),
    find: withTable(id("find", ["title", "field", "submit", "invalid", "searching", "notFound", "byId", "noUsername", "own", "balance"]), {
      byName: (label: string): ReactNode =>
        t.rich("settings.identities.find.byName", { username: createElement("span", { className: "verbatim" }, `@${label}`) }),
    }),
  },
);

/** The copy of a failed identity read or action, by code. */
const BY_CODE: Record<string, keyof typeof ERRORS> = {
  "platform.unavailable": "unavailable",
  "platform.context_unavailable": "context",
  "platform.trust_mismatch": "trust",
  "identity.not_found": "notFound",
  "platform.timeout": "timeout",
  "platform.proof_invalid": "proof",
};

const ERRORS = id("errors", ["unavailable", "context", "trust", "notFound", "timeout", "proof"]);

const codeText = (code: string) => (Object.hasOwn(BY_CODE, code) ? ERRORS[BY_CODE[code]] : t("settings.identities.errors.code", { code }));

export function identityErrorText(e: unknown): string {
  return isAppError(e) ? codeText(e.code) : t("settings.identities.errors.unknown");
}

export const shortId = (id: string) => (id.length > 12 ? `${id.slice(0, 6)}…${id.slice(-6)}` : id);

/** One row of the list (L4). */
export interface IdentityRow {
  identity: string;
  /** "@name", or the names state's text (DP1-08 D23). */
  username: string;
  /** It owns no name: the row offers DP1-09's credits path (D5). */
  noName: boolean;
  initials: string;
  isMain: boolean;
  index: string;
  /** The credit balance's credits; `null` while unknown. */
  credits: string | null;
  /** The balance may be behind: the row says "Updating…" beside it. */
  stale: boolean;
  unverified: boolean;
}

export function identityRow(i: IdentitySummary): IdentityRow {
  const h = headerModel(i);
  return {
    identity: i.identity,
    username: h.username,
    noName: h.names === "none",
    initials: h.initials,
    isMain: i.isMain,
    index: IDENTITIES_COPY.index(i.index),
    credits: i.balance,
    stale: i.balanceStale,
    unverified: i.unverified,
  };
}

/** The list (L1–L5); rows in index order, as the engine has them. */
export type ListModel = { kind: "loading" } | { kind: "failed" } | { kind: "none" } | { kind: "rows"; rows: IdentityRow[] };

export function listModel(q: { data?: IdentitySummary[]; isError: boolean }): ListModel {
  if (q.data === undefined) return q.isError ? { kind: "failed" } : { kind: "loading" };
  if (q.data.length === 0) return { kind: "none" };
  return { kind: "rows", rows: [...q.data].sort((a, b) => a.index - b.index).map(identityRow) };
}

const PURPOSE: Readonly<Record<KeyPurposeName, string>> = id("purpose", ["authentication", "encryption", "decryption", "transfer", "system", "voting", "owner"]);

const LEVEL: Readonly<Record<SecurityLevelName, string>> = id("level", ["master", "critical", "high", "medium"]);

const KEY_TYPE: Readonly<Record<KeyTypeName, string>> = id("keyType", ["ecdsaSecp256k1", "bls12381", "ecdsaHash160", "bip13ScriptHash", "eddsaHash160", "ecdsaP384", "postQuantum"]);

/** DashPay's system contract, the same id on every network (dpp `dashpay_contract::ID`). */
export const DASHPAY_CONTRACT_ID = "Bwr4WHCPz5rFVAD87RqTs3izo4zpzwsEdKPWUT1NS1C7";

/** One row of the keys table. */
export interface KeyRow {
  id: number;
  purpose: string;
  level: string;
  type: string;
  status: "enabled" | "disabled" | "readOnly";
  statusText: string;
  /** The contract the key is bound to; `null` when it is not. */
  bound: string | null;
}

export function keyRow(k: IdentityKeyInfo): KeyRow {
  const status = k.disabledAt !== null ? "disabled" : k.readOnly ? "readOnly" : "enabled";
  const dashpay = k.contractBound === DASHPAY_CONTRACT_ID && k.contractBoundDocumentType === "contactRequest";
  const bound = k.contractBound === null ? null : dashpay ? IDENTITIES_COPY.boundDashPay : shortId(k.contractBound);
  return {
    id: k.id,
    purpose: PURPOSE[k.purpose],
    level: LEVEL[k.securityLevel],
    type: KEY_TYPE[k.keyType],
    status,
    statusText: IDENTITIES_COPY.status[status],
    bound,
  };
}

export const keyRows = (keys: IdentityKeyInfo[]) => [...keys].sort((a, b) => a.id - b.id).map(keyRow);

/** What the look-up field holds: nothing, something that is neither an identity id nor a
 * username, or the query to send (trimmed). The engine checks it again. */
export type FindInput = { kind: "empty" } | { kind: "invalid" } | { kind: "query"; query: string };

export const BASE58_ID = /^[1-9A-HJ-NP-Za-km-z]{42,44}$/;
const LABEL = /^[A-Za-z0-9](?:[A-Za-z0-9-]{1,61}[A-Za-z0-9])$/;

export function findInput(text: string): FindInput {
  const t = text.trim();
  if (t === "") return { kind: "empty" };
  const label = t.replace(/^@/, "").replace(/\.dash$/i, "");
  if (BASE58_ID.test(t)) return { kind: "query", query: t };
  if (LABEL.test(label)) return { kind: "query", query: label };
  return { kind: "invalid" };
}

/** A found identity as the panel shows it. */
export interface FoundModel {
  identity: string;
  how: ReactNode;
  usernames: string;
  credits: string | null;
  revision: string;
  keys: KeyRow[];
  own: boolean;
  unverified: boolean;
}

export function foundModel(f: FoundIdentity): FoundModel {
  const C = IDENTITIES_COPY.find;
  return {
    identity: f.identity,
    how: f.foundBy.kind === "name" ? C.byName(f.foundBy.label) : C.byId,
    usernames: f.names.length > 0 ? f.names.map((n) => `@${n}`).join(t("common.listSeparator")) : C.noUsername,
    credits: f.balance,
    revision: f.revision === null ? IDENTITIES_COPY.unknown : String(f.revision),
    keys: keyRows(f.publicKeys),
    own: f.own,
    unverified: f.unverified,
  };
}

/** Refresh all's line (D9). */
export function refreshAllText(results: IdentityRefresh[]): { ok: boolean; text: string } {
  const failed = results.filter((r) => r.failureCode !== null);
  if (failed.length === 0) return { ok: true, text: IDENTITIES_COPY.refreshed(results.length) };
  const first = codeText(failed[0].failureCode!);
  return { ok: false, text: t("settings.identities.refreshFailed", { count: failed.length, reason: first }) };
}

export const discoverText = (n: number) => (n === 0 ? IDENTITIES_COPY.foundNone : IDENTITIES_COPY.found(n));

type Api = Pick<
  Backend,
  | "setMainIdentity"
  | "identityRefresh"
  | "identityRefreshAll"
  | "identityFind"
  | "discoverIdentities"
  | "setMainName"
  | "authorize"
  | "revokeGrant"
  | "lockStatus"
  | "paymentAuthentication"
  | "unlock"
  | "unlockMixingOnly"
>;

/** The page's line after an action: which row it is on (`null`: the header's), and whether it
 * failed. */
export interface ActionResult {
  identity: string | null;
  ok: boolean;
  text: string;
}

export type FindState =
  | { kind: "idle" }
  | { kind: "invalid" }
  | { kind: "searching"; query: string }
  | { kind: "notFound" }
  | { kind: "failed"; text: string; query: string }
  | { kind: "found"; found: FoundModel };

/** The page's actions, one at a time; the list re-reads on the `Platform{Identities}` signal the
 * engine sends after each write (D3), so nothing here holds the list. */
export class IdentitiesModel extends Model {
  /** What runs: `setMain:<id>`, `refresh:<id>`, `refreshAll`, `discover`, `mainName:<id>`. */
  running: string | null = null;
  result: ActionResult | null = null;
  find: FindState = { kind: "idle" };
  readonly grants: GrantModel;
  #findSeq = 0;

  constructor(
    private readonly api: Api,
    readonly walletId: string,
  ) {
    super();
    this.grants = new GrantModel(api);
    this.grants.subscribe(() => this.changed());
  }

  /** Runs `call` unless an action runs; its line is the answer's (`null`: none) or the failure's. */
  async #run(what: string, identity: string | null, call: () => Promise<{ ok: boolean; text: string } | null>): Promise<void> {
    if (this.running !== null) return;
    this.running = what;
    this.result = null;
    this.changed();
    try {
      const r = await call();
      this.result = r && { identity, ...r };
    } catch (e) {
      this.result = { identity, ok: false, text: identityErrorText(e) };
    } finally {
      this.running = null;
      this.changed();
    }
  }

  setMain(identity: string) {
    return this.#run(`setMain:${identity}`, identity, async () => {
      await this.api.setMainIdentity(this.walletId, identity);
      return { ok: true, text: IDENTITIES_COPY.mainSet };
    });
  }

  setMainName(identity: string, label: string) {
    return this.#run(`mainName:${identity}`, identity, async () => {
      try {
        await this.api.setMainName(this.walletId, identity, label);
        return null;
      } catch (e) {
        // A name lost since the sheet read its names (review S1).
        if (hasCode(e, "invalid_argument")) return { ok: false, text: IDENTITIES_COPY.detail.notOwned };
        throw e;
      }
    });
  }

  refresh(identity: string) {
    return this.#run(`refresh:${identity}`, identity, async () => {
      await this.api.identityRefresh(this.walletId, identity);
      return { ok: true, text: IDENTITIES_COPY.refreshedOne };
    });
  }

  refreshAll() {
    return this.#run("refreshAll", null, async () => refreshAllText(await this.api.identityRefreshAll(this.walletId)));
  }

  /** Find my identities: same-seed discovery under an identity-scan grant (D5). */
  discover() {
    return this.#run("discover", null, async () => {
      const r = await this.grants.withGrant({ kind: "identityScan" }, this.walletId, (g) => this.api.discoverIdentities(this.walletId, g.id), undefined, undefined, nothingReviewed("identity-scan"));
      return r === null ? null : { ok: true, text: discoverText(r.value) };
    });
  }

  /** Looks `text` up (read-only, D6); a newer look-up overtakes an older one's answer. */
  async lookUp(text: string) {
    const input = findInput(text);
    const seq = ++this.#findSeq;
    if (input.kind !== "query") {
      this.find = input.kind === "invalid" ? { kind: "invalid" } : { kind: "idle" };
      this.changed();
      return;
    }
    this.find = { kind: "searching", query: input.query };
    this.changed();
    let next: FindState;
    try {
      const found = await this.api.identityFind(this.walletId, input.query);
      next = found === null ? { kind: "notFound" } : { kind: "found", found: foundModel(found) };
    } catch (e) {
      next = hasCode(e, "invalid_argument") ? { kind: "invalid" } : { kind: "failed", text: identityErrorText(e), query: input.query };
    }
    if (seq !== this.#findSeq) return;
    this.find = next;
    this.changed();
  }

  clearFind() {
    this.#findSeq++;
    this.find = { kind: "idle" };
    this.changed();
  }
}

const models = new Map<string, IdentitiesModel>();

/** The page's model for `walletId`, kept across visits so a running action keeps its line. */
export function identitiesFor(api: Api, walletId: string): IdentitiesModel {
  let m = models.get(walletId);
  if (!m) {
    m = new IdentitiesModel(api, walletId);
    models.set(walletId, m);
  }
  return m;
}
