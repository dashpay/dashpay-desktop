// Buying, listing, delisting and transferring a DPNS name for the window's wallet and one of its
// identities. Each write sizes its `platformOp` grant with `grant_request` (the engine's own bound,
// the most the write may spend) and gets it through the GrantModel, so the passphrase sheet shows
// when the vault needs it. One action runs at a time. After a refusal the name is read again, so
// the screen shows what Platform holds now.

import { hasCode, type Backend } from "../api/backend";
import { errorMessage } from "../api/errorText";
import type { AuthGrant } from "../api/generated/types";
import type { ErrorCode } from "../api/generated/commands";
import type { GrantAction, MarketplaceName } from "../api/generated/types";
import { platformHoldText } from "../api/platformHold";
import { t } from "../i18n";
import { Model } from "../onboarding/model";
import { PAYMENT_PROMPT, type GrantModel, type NamedRequest } from "../tools/grant";

export type TradeApi = Pick<Backend, "grantRequest" | "marketplaceNameState" | "marketplaceSetPrice" | "marketplaceDelist" | "marketplacePurchase" | "marketplaceTransfer">;

export type TradeKind = "buy" | "list" | "delist" | "transfer";

export interface TradeOutcome {
  kind: TradeKind;
  ok: boolean;
  text: string;
}

const APPROVAL_ENDED: ErrorCode[] = ["platform.cancelled", "platform.needs_grant", "platform.lease_revoked", "platform.lease_expired", "platform.grant_exceeded"];

/** The words for a refused write; anything else falls back to the error's own message. A write
 * that timed out may still land, so it is never worded as a plain retry. */
export function tradeError(e: unknown): string {
  const held = platformHoldText(e);
  if (held) return held;
  if (hasCode(e, "platform.insufficient_credits")) return t("marketplace.errors.credits");
  if (hasCode(e, "platform.price_changed")) return t("marketplace.errors.priceMoved");
  if (hasCode(e, "platform.not_for_sale")) return t("marketplace.errors.notForSale");
  if (hasCode(e, "platform.unavailable")) return t("marketplace.errors.platform");
  if (hasCode(e, "platform.timeout") || hasCode(e, "platform.broadcast_unknown") || hasCode(e, "platform.will_be_sent")) return t("marketplace.errors.maybeSent");
  if (APPROVAL_ENDED.some((c) => hasCode(e, c))) return t("marketplace.errors.askAgain");
  if (hasCode(e, "vault.locked") || hasCode(e, "platform.signer_unavailable")) return t("marketplace.errors.locked");
  if (hasCode(e, "invalid_argument")) return t("marketplace.errors.invalid");
  return errorMessage(e);
}

/** The writes that hand the username over, now or to whoever pays its price: each is asked for. */
const HANDS_OVER: ReadonlySet<TradeKind> = new Set(["list", "transfer"]);

const DONE: Record<TradeKind, (label: string) => string> = {
  buy: (label) => t("marketplace.done.bought", { name: label }),
  list: (label) => t("marketplace.done.listed", { name: label }),
  delist: (label) => t("marketplace.done.delisted", { name: label }),
  transfer: (label) => t("marketplace.done.transferred", { name: label }),
};

export class MarketplaceTrade extends Model {
  running: TradeKind | null = null;
  outcome: TradeOutcome | null = null;

  constructor(
    private readonly api: TradeApi,
    readonly grants: GrantModel,
    private readonly walletId: string,
    private readonly identity: string,
    /** The name after a write, or `null` after a refusal: read everything again. */
    private readonly done: (name: MarketplaceName | null) => void,
  ) {
    super();
  }

  get busy(): boolean {
    return this.running !== null;
  }

  /** Buys `name` at the price the user saw; Platform refuses it if the price moved since. */
  buy(name: MarketplaceName): Promise<TradeOutcome | null> {
    const price = name.price;
    if (price === null) return Promise.resolve(null);
    return this.#run(
      "buy",
      name.label,
      { kind: "marketplacePurchase", price },
      (g) => this.api.marketplacePurchase(this.walletId, this.identity, name.label, price, g.id),
      async () => {
        const now = await this.api.marketplaceNameState(this.walletId, name.label).catch(() => undefined);
        if (now === undefined) return null;
        if (now?.ownerId === this.identity) return { landed: now };
        if (now !== null && now.ownerId === name.ownerId && now.price === price) return null;
        if (now !== null && now.ownerId === name.ownerId && now.price !== null) return { text: t("marketplace.errors.priceChanged", { name: name.label }) };
        return { text: t("marketplace.errors.sold", { name: name.label }) };
      },
    );
  }

  /** Lists `name` (or changes its price) at `price` credits. `named`: what the press that asked
   * named, taken before the price was read. */
  list(name: MarketplaceName, price: string, ...said: [named?: NamedRequest]): Promise<TradeOutcome | null> {
    return this.#run(
      "list",
      name.label,
      { kind: "marketplaceWrite" },
      (g) => this.api.marketplaceSetPrice(this.walletId, this.identity, name.label, price, g.id),
      undefined,
      ...said,
    );
  }

  delist(name: MarketplaceName): Promise<TradeOutcome | null> {
    return this.#run("delist", name.label, { kind: "marketplaceWrite" }, (g) =>
      this.api.marketplaceDelist(this.walletId, this.identity, name.label, g.id),
    );
  }

  /** Gives `name` to the identity `recipient`; it cannot be undone from this wallet. */
  transfer(name: Pick<MarketplaceName, "label">, recipient: string): Promise<TradeOutcome | null> {
    return this.#run("transfer", name.label, { kind: "marketplaceWrite" }, (g) =>
      this.api.marketplaceTransfer(this.walletId, this.identity, name.label, recipient, g.id),
    );
  }

  /** Cancels a grant request still waiting for its passphrase. */
  cancel() {
    this.grants.cancel();
  }

  clear() {
    this.outcome = null;
    this.changed();
  }

  async #run(
    kind: TradeKind,
    label: string,
    action: GrantAction,
    write: (grant: AuthGrant) => Promise<MarketplaceName>,
    /** After a refusal: the name's state says the write landed after all, or what changed. */
    explain: () => Promise<{ landed: MarketplaceName } | { text: string } | null> = async () => null,
    // What the press that starts this named, taken before anything is awaited; a caller that took
    // it itself is taken at its word, even when it is nothing.
    ...said: [named?: NamedRequest]
  ): Promise<TradeOutcome | null> {
    const named = said.length > 0 ? said[0] : this.grants.pressed();
    if (this.busy) return null;
    this.running = kind;
    // Buying pays the seller: the passphrase prompt says so (DEC-1058 #8).
    this.grants.prompt = kind === "buy" ? PAYMENT_PROMPT : null;
    this.outcome = null;
    this.changed();
    let outcome: TradeOutcome | null = null;
    try {
      const since = this.grants.epoch;
      const { maxDuffs, maxCredits } = await this.api.grantRequest(this.walletId, this.identity, action);
      const got = await this.grants.withGrant({ kind: "platformOp", maxDuffs, maxCredits, handsOver: HANDS_OVER.has(kind) }, this.walletId, write, since, undefined, named);
      if (got) {
        outcome = { kind, ok: true, text: DONE[kind](label) };
        this.done(got.value);
      }
    } catch (e) {
      const why = await explain();
      if (why && "landed" in why) {
        outcome = { kind, ok: true, text: DONE[kind](label) };
        this.done(why.landed);
      } else {
        outcome = { kind, ok: false, text: why?.text ?? tradeError(e) };
        this.done(null);
      }
    } finally {
      this.running = null;
      this.outcome = outcome;
      this.changed();
    }
    return outcome;
  }
}
