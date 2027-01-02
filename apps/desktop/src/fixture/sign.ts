// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// `dashpay://sign` for the fixture backend: dw-app's inbox (`SignLinks`) and `app_sign_*`
// commands, covering every review, warning, refusal, wrong-wallet, and retry-broadcast state.

import type { AppError } from "../api/generated/commands";
import type { GrantPurposeSpec, LinkRoute, SignSheet } from "../api/generated/types";
import type { DashPayWorld } from "./dashpay";
import type { Handlers } from "./handlers";
import { FIXTURE_WALLET_ID, SECOND_WALLET_ID, type FixtureGrant, type World } from "./scenarios";
import { FIXTURE_NOW } from "./wallet";

const fail = (code: AppError["code"], message: string, data: AppError["data"] = null): AppError => ({ code, message, data });

/** One fixture signing request per scripted outcome, by inbox id (32 hex digits). */
export const SIGN_LINKS = {
  ok: "519a0000000000000000000000000001",
  masterKey: "519a0000000000000000000000000002",
  batch: "519a0000000000000000000000000003",
  partial: "519a0000000000000000000000000004",
  stale: "519a0000000000000000000000000005",
  wrongNetwork: "519a0000000000000000000000000006",
  wrongWallet: "519a0000000000000000000000000007",
  unknownIdentity: "519a0000000000000000000000000008",
  noEligibleKey: "519a0000000000000000000000000009",
  broadcastFailed: "519a000000000000000000000000000a",
  rejected: "519a000000000000000000000000000b",
  credits: "519a000000000000000000000000000c",
  engine: "519a000000000000000000000000000d",
} as const;

export type SignOutcome = keyof typeof SIGN_LINKS;

/** What the engine's sheet says of a request, without the parts the fixture fills in: the
 * `engine` request shows `world.signSheet`, a sheet captured from the real engine. */
export type EngineSignSheet = Omit<SignSheet, "identity" | "username" | "returnsTo" | "expiresAtSecs" | "blockTimeMs" | "grant">;

export interface FixtureSign {
  outcome: SignOutcome;
  returnsTo: string | null;
  answer: "ok" | "declined" | "refused" | null;
  started: boolean;
  parked: boolean;
  returned: boolean;
  dismissed: boolean;
  retries: number;
}

export const SIGN_HOST = "gov.dashhq.example";

const base58 = (seed: string) => (seed + "1111111111111111111111111111111111111111111").slice(0, 44);
export const SIGN_APP_ID = base58("6GovDashHqCntrct9mZxWb6nH");
export const SIGN_APP_OWNER = base58("5GovOwnerMk2Lq9XzDhcP4fT");
const RECIPIENT = base58("7BobRecipntCntrctBm9xWb6n");
const PROPOSAL_CONTRACT = base58("8GovPrposlCntrctAq3vK8tQ");
const UNKNOWN_ID = base58("9UnknownIdnttyMk2Lq9XzDh");
const GRANT_IDENTITY_HEX = "4e".repeat(32);
const TRANSITION_HASH = "3b7e".repeat(16);
export const SIGN_TX_ID = "9f4c".repeat(16);

const signOf = (w: World) => (w.sign ??= {});

export function takeSign(w: World, route: LinkRoute): LinkRoute {
  if (route.kind !== "appSign") return route;
  const outcome = (Object.keys(SIGN_LINKS) as SignOutcome[]).find((k) => SIGN_LINKS[k] === route.linkId) ?? "ok";
  signOf(w)[route.linkId] = {
    outcome,
    returnsTo: route.returnsTo,
    answer: null,
    started: false,
    parked: false,
    returned: false,
    dismissed: false,
    retries: 0,
  };
  return route;
}

export function signRoute(text: string): LinkRoute | null {
  return /^dashpay:\/\/sign\?/i.test(text.trim()) ? { kind: "appSign", linkId: SIGN_LINKS.ok, returnsTo: null } : null;
}

function link(w: World, linkId: string): FixtureSign {
  const found = signOf(w)[linkId];
  if (!found || found.dismissed) throw fail("invalid_argument", "invalid argument: no such signing request");
  return found;
}

function refuse(l: FixtureSign, error: AppError): AppError {
  l.answer ??= "refused";
  return error;
}

export interface SignDeps {
  wallet: (w: World, walletId: string) => unknown;
  dashpay: (w: World, walletId: string) => DashPayWorld;
  grant: (w: World, id: string, walletId: string, kinds: GrantPurposeSpec["kind"][]) => FixtureGrant | null;
  useGrant: (w: World, id: string) => void;
}

export function signHandlers({ wallet, dashpay, grant, useGrant }: SignDeps): Handlers {
  const buildSheet = (w: World, walletId: string, linkId: string): SignSheet => {
    const l = link(w, linkId);
    wallet(w, walletId);
    if (l.answer !== null || l.started) throw fail("sign.answered", "sign.answered");
    if (l.outcome === "wrongNetwork") {
      throw refuse(l, fail("sign.network", "sign.network", { kind: "connectNetwork", requested: "mainnet" }));
    }
    if (l.outcome === "stale") {
      throw refuse(l, fail("sign.stale", "sign.stale"));
    }
    if (l.outcome === "unknownIdentity") {
      throw refuse(l, fail("sign.unknown_identity", "sign.unknown_identity", { kind: "signUnknownIdentity", identity: UNKNOWN_ID }));
    }
    if (l.outcome === "wrongWallet" && walletId === FIXTURE_WALLET_ID) {
      const target = w.wallets.find((x) => x.summary.walletId === SECOND_WALLET_ID);
      const targetName = target?.summary.name ?? "Savings";
      const targetId = (w.dashpayOf?.[SECOND_WALLET_ID] ?? dashpay(w, walletId)).identities[0]?.identity ?? RECIPIENT;
      throw fail("sign.wrong_wallet", "sign.wrong_wallet", {
        kind: "signWrongWallet",
        walletId: SECOND_WALLET_ID,
        walletName: targetName,
        identity: targetId,
        username: "savings_alice",
      });
    }
    if (l.outcome === "noEligibleKey") {
      throw refuse(l, fail("sign.no_eligible_key", "sign.no_eligible_key"));
    }

    const dp = dashpay(w, walletId);
    const id = dp.identities[0] ?? (l.outcome === "wrongWallet" && walletId === SECOND_WALLET_ID ? { identity: RECIPIENT, mainName: "savings_alice" } : undefined);
    if (!id) {
      throw refuse(l, fail("sign.unknown_identity", "sign.unknown_identity", { kind: "signUnknownIdentity", identity: UNKNOWN_ID }));
    }

    const nowMs = FIXTURE_NOW.getTime();
    const expiresAtSecs = Math.floor(nowMs / 1000) + 600;

    if (l.outcome === "engine") {
      const sheet = w.signSheet;
      if (!sheet) throw fail("invalid_argument", "invalid argument: no engine sheet in the world");
      return {
        ...sheet,
        transitionHash: TRANSITION_HASH,
        identity: id.identity,
        username: id.mainName,
        returnsTo: l.returnsTo,
        expiresAtSecs,
        blockTimeMs: nowMs,
        grant: { kind: "appSign", identity: GRANT_IDENTITY_HEX, transitionHash: TRANSITION_HASH, keyId: sheet.signingKey.keyId },
      };
    }

    if (l.outcome === "masterKey") {
      return {
        identity: id.identity,
        username: id.mainName,
        transitionHash: TRANSITION_HASH,
        signingKey: { keyId: 0, purpose: "AUTHENTICATION", securityLevel: "MASTER", keyType: "ECDSA_SECP256K1" },
        appId: SIGN_APP_ID,
        appOwner: SIGN_APP_OWNER,
        returnsTo: l.returnsTo,
        expiresAtSecs,
        blockTimeMs: nowMs,
        kind: "identityUpdate",
        summary: "Update identity keys: add 1 key, disable 1 key",
        summaryAmount: null,
        warnings: ["masterKey"],
        fields: [
          { label: "Identity", value: id.identity, mono: true },
          { label: "Revision", value: "3", mono: false },
          { label: "Nonce", value: "12", mono: false },
        ],
        items: [
          {
            heading: "Add key #7 (AUTHENTICATION · HIGH)",
            fields: [
              { label: "Algorithm", value: "ECDSA_SECP256K1", mono: true },
              { label: "Contract bounds", value: PROPOSAL_CONTRACT, mono: true },
            ],
            warning: null,
          },
          {
            heading: "Disable key #2",
            fields: [],
            warning: null,
          },
        ],
        rawFieldsJson: JSON.stringify({ identityId: id.identity, revision: 3, nonce: 12, addPublicKeys: [{ id: 7, level: "HIGH" }], disablePublicKeys: [2] }, null, 2),
        descriptionComplete: true,
        userFeeIncrease: 0,
        grant: { kind: "appSign", identity: GRANT_IDENTITY_HEX, transitionHash: TRANSITION_HASH, keyId: 0 },
      };
    }

    if (l.outcome === "batch") {
      return {
        identity: id.identity,
        username: id.mainName,
        transitionHash: TRANSITION_HASH,
        signingKey: { keyId: 2, purpose: "AUTHENTICATION", securityLevel: "HIGH", keyType: "ECDSA_SECP256K1" },
        appId: SIGN_APP_ID,
        appOwner: SIGN_APP_OWNER,
        returnsTo: l.returnsTo,
        expiresAtSecs,
        blockTimeMs: nowMs,
        kind: "batch",
        summary: "Governance vote and proposal comment (2 actions)",
        summaryAmount: null,
        warnings: ["feeIncrease"],
        fields: [{ label: "Identity", value: id.identity, mono: true }],
        items: [
          {
            heading: "Create “vote” document",
            fields: [
              { label: "Contract", value: PROPOSAL_CONTRACT, mono: true },
              { label: "Document ID", value: base58("4VoteDocId9xWb6nH9cF4j"), mono: true },
              { label: "Data", value: "{\"proposal\":\"dash-q4-core\",\"choice\":\"YES\"}", mono: true },
            ],
            warning: null,
          },
          {
            heading: "Create “comment” document",
            fields: [
              { label: "Contract", value: PROPOSAL_CONTRACT, mono: true },
              { label: "Document ID", value: base58("4CmmntDocId9xWb6nH9cF4j"), mono: true },
              { label: "Data", value: "{\"body\":\"Approved for milestone 2\"}", mono: true },
            ],
            warning: null,
          },
        ],
        rawFieldsJson: JSON.stringify({ ownerId: id.identity, userFeeIncrease: 15, transitions: [{ action: "create", type: "vote" }, { action: "create", type: "comment" }] }, null, 2),
        descriptionComplete: true,
        userFeeIncrease: 15,
        grant: { kind: "appSign", identity: GRANT_IDENTITY_HEX, transitionHash: TRANSITION_HASH, keyId: 2 },
      };
    }

    if (l.outcome === "partial") {
      return {
        identity: id.identity,
        username: id.mainName,
        transitionHash: TRANSITION_HASH,
        signingKey: { keyId: 1, purpose: "AUTHENTICATION", securityLevel: "CRITICAL", keyType: "ECDSA_SECP256K1" },
        appId: null,
        appOwner: null,
        returnsTo: l.returnsTo,
        expiresAtSecs,
        blockTimeMs: nowMs,
        kind: "dataContractUpdate",
        summary: "Update data contract",
        summaryAmount: null,
        warnings: ["partialDescription"],
        fields: [
          { label: "Contract", value: PROPOSAL_CONTRACT, mono: true },
          { label: "Version", value: "2", mono: false },
        ],
        items: [],
        rawFieldsJson: JSON.stringify({ dataContract: { id: PROPOSAL_CONTRACT, version: 2, documentSchemas: { vote: { type: "object" } } } }, null, 2),
        descriptionComplete: false,
        userFeeIncrease: 0,
        grant: { kind: "appSign", identity: GRANT_IDENTITY_HEX, transitionHash: TRANSITION_HASH, keyId: 1 },
      };
    }

    // Default (`ok`, `broadcastFailed`, `rejected`, `credits`, switched `wrongWallet`):
    // Identity credit transfer.
    return {
      identity: id.identity,
      username: id.mainName,
      transitionHash: TRANSITION_HASH,
      signingKey: { keyId: 3, purpose: "TRANSFER", securityLevel: "CRITICAL", keyType: "ECDSA_SECP256K1" },
      appId: SIGN_APP_ID,
      appOwner: SIGN_APP_OWNER,
      returnsTo: l.returnsTo,
      expiresAtSecs,
      blockTimeMs: nowMs,
      kind: "identityCreditTransfer",
      summary: "Transfer 0.015 DASH (1500000000 credits)",
      summaryAmount: "0.015 DASH",
      warnings: ["movesFunds"],
      fields: [
        { label: "Recipient", value: RECIPIENT, mono: true },
        { label: "Amount", value: "0.015 DASH (1500000000 credits)", mono: false },
        { label: "Nonce", value: "7", mono: false },
      ],
      items: [],
      rawFieldsJson: JSON.stringify({ identityId: id.identity, recipientId: RECIPIENT, amount: 1500000000, nonce: 7, userFeeIncrease: 0 }, null, 2),
      descriptionComplete: true,
      userFeeIncrease: 0,
      grant: { kind: "appSign", identity: GRANT_IDENTITY_HEX, transitionHash: TRANSITION_HASH, keyId: 3 },
    };
  };

  return {
    app_sign_sheet: ({ walletId, linkId }, { world }) => buildSheet(world, walletId, linkId),
    app_sign_approve: ({ walletId, linkId, grant: id }, { world }) => {
      const sheet = buildSheet(world, walletId, linkId);
      const l = link(world, linkId);
      const g = grant(world, id, walletId, ["appSign"]);
      if (
        !g ||
        g.grant.purpose.kind !== "appSign" ||
        sheet.grant.kind !== "appSign" ||
        g.grant.purpose.identity !== sheet.grant.identity ||
        g.grant.purpose.transitionHash !== sheet.transitionHash ||
        g.grant.purpose.keyId !== sheet.signingKey.keyId
      ) {
        throw fail("platform.grant_invalid", "grant invalid");
      }
      useGrant(world, id);
      l.started = true;
      if (l.outcome === "credits") {
        l.parked = true;
        throw fail("sign.credits", "sign.credits", { kind: "credits", needed: "1500000000", available: "500000000" });
      }
      if (l.outcome === "rejected") {
        throw refuse(l, fail("sign.rejected", "sign.rejected"));
      }
      if (l.outcome === "broadcastFailed") {
        l.parked = true;
        throw fail("sign.broadcast_failed", "sign.broadcast_failed");
      }
      l.answer = "ok";
      return { identity: sheet.identity, keyId: sheet.signingKey.keyId, transactionId: SIGN_TX_ID };
    },
    app_sign_retry_broadcast: ({ walletId, linkId }, { world }) => {
      wallet(world, walletId);
      const l = link(world, linkId);
      if (!l.parked) throw fail("sign.nothing_to_retry", "sign.nothing_to_retry");
      l.retries += 1;
      l.parked = false;
      l.answer = "ok";
      const identity = dashpay(world, walletId).identities[0]?.identity ?? "";
      return { identity, keyId: 3, transactionId: SIGN_TX_ID };
    },
    app_sign_deny: ({ linkId }, { world }) => {
      const l = link(world, linkId);
      if (l.started || l.answer !== null) throw fail("sign.answered", "sign.answered");
      l.answer = "declined";
      return null;
    },
    app_sign_return: ({ linkId }, { world }) => {
      const l = link(world, linkId);
      if (l.returnsTo === null || l.answer === null) throw fail("invalid_argument", "invalid argument: no return link to open");
      l.returned = true;
      return null;
    },
    app_sign_dismiss: ({ walletId, linkId }, { world }) => {
      wallet(world, walletId);
      const l = signOf(world)[linkId];
      if (l) Object.assign(l, { dismissed: true, parked: false });
      return null;
    },
  };
}
