// A CardsRelay card paid straight from Shielded: the seller's invoice names a Shielded address, so one
// send pays it and nothing goes through the Dash wallet (funding.ts moves the Dash there first, for
// sellers who take Core payments alone). To the buyer it is the same checkout, review and one Send.
// How an order is paid is fixed when it is placed: `cardsrelayNetwork` chooses then.

import { useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useRef } from "react";
import type { Backend } from "../../api/backend";
import type { CardsRelayNetwork, GiftInvoice, NetworkInfo, ShieldedSpendQuote, ShieldedStatus, TxEstimate } from "../../api/generated/types";
import { Said } from "../../api/errorText";
import { CREDITS_PER_DUFF } from "../../api/pending";
import { keys, useBackend, useShieldedMost, useShieldedStatus, useWalletScanned } from "../../api/queries";
import { readScanned } from "../../api/walletScanned";
import { outsideShieldedSpend, shieldedErrorText, shieldedSettled } from "../../shielded/flow";
import { shieldedSpendsOff } from "../../shielded/spends";
import type { DirectPayment } from "../pay/model";
import type { DraftApi } from "../pay/useDraft";
import { useFormats } from "../ShieldedSheet";

class InvoiceRefusal extends Said {
  constructor(private readonly read: () => string) {
    super();
  }

  override get message() {
    return this.read();
  }
}

/** What an order placed now may cost above its estimate, in percent: the seller's price for Dash is not this
 * wallet's, and an order Shielded then can't pay whole would have to be placed again. */
const PRICE_ROOM_PERCENT = 5n;

const withRoom = (needed: bigint): bigint => (needed * (100n + PRICE_ROOM_PERCENT)) / 100n;

const creditsOf = (duffs: bigint): string => String(duffs * CREDITS_PER_DUFF);

/** Whether Shielded can send right now without asking anything first (a spend whose record was lost). */
export const shieldedSends = (status: ShieldedStatus | null): boolean => !!status?.active && status.ready && !shieldedSpendsOff(status) && status.unrecordedSpends.length === 0;

/** How to place a CardsRelay order of about `needed` duffs the Dash wallet can't pay alone: `shielded` where
 * one send from Shielded pays all of it, else `core` (which funding.ts may still fund from both). Before the
 * wallet's first scan is done the Dash wallet only seems short, as for a move (`refuseUnscanned`). */
export async function cardsrelayNetwork(api: Pick<Backend, "shieldedStatus" | "shieldedReceiveAddress" | "shieldedSendQuote" | "syncStatus" | "walletScanHeight">, walletId: string, needed: bigint): Promise<CardsRelayNetwork> {
  try {
    if (!shieldedSends(await api.shieldedStatus(walletId)) || !(await readScanned(api, walletId))) return "core";
    // The seller's address comes with the order: the wallet's own is quoted, at the same fee.
    const { address } = await api.shieldedReceiveAddress(walletId);
    await api.shieldedSendQuote(walletId, address, creditsOf(withRoom(needed)));
    return "shielded";
  } catch {
    return "core";
  }
}

/** Whether `cardsrelayNetwork` will place an order of about `needed` duffs as `shielded` (`null`: nothing to
 * place). It can where Shielded could not first move the same Dash to the Dash wallet: a small card's room
 * for the price is less than the move's fee and the payment's. `undefined` while it is being read. */
export function useShieldedPaysWhole(walletId: string, needed: bigint | null): boolean | undefined {
  const wanted = needed !== null;
  const status = useShieldedStatus(walletId, false, wanted);
  const scanned = useWalletScanned(walletId, wanted);
  const usable = shieldedSends(status.data ?? null) && scanned !== false;
  const most = useShieldedMost(walletId, "send", wanted && usable);
  if (!wanted) return false;
  if (status.isPending || (usable && scanned === undefined) || (usable && most.isPending)) return undefined;
  return usable && !!most.data && BigInt(most.data.one) >= withRoom(needed) * CREDITS_PER_DUFF;
}

/** A Shielded send's quote as the review shows it. The quote's caps ride on it through the query cache. */
export type DirectEstimate = TxEstimate & { directGrant?: ShieldedSpendQuote["grant"] };

export function directEstimate(duffs: number, quote: ShieldedSpendQuote): DirectEstimate {
  return {
    fee: Number((BigInt(quote.feeCredits) + CREDITS_PER_DUFF - 1n) / CREDITS_PER_DUFF),
    sizeBytes: 0,
    inputCount: 1,
    change: null,
    totalSent: duffs,
    leftOver: 0,
    waitsForIncoming: false,
    spendsFullyMixed: false,
    earlier: [],
    directGrant: quote.grant,
  };
}

const noDraft = () => Promise.reject(new Error("a Shielded payment has no transaction draft"));
const nothing = () => Promise.resolve();

/** The checkout's draft of a CardsRelay order paid from Shielded (`invoice`: its Shielded address and amount).
 * `active`: this order is one; otherwise nothing is read. */
export function useShieldedInvoice(walletId: string, orderId: string, invoice: GiftInvoice, network: NetworkInfo, active: boolean): DraftApi {
  const b = useBackend();
  const client = useQueryClient();
  // A quote stands on the notes it was read from: read again once Shielded has synced or its balance
  // moved, and after a send, whose refusal may be the quote's own (its fee rose past its caps).
  const requote = useCallback(() => void client.invalidateQueries({ queryKey: [...keys.coinsAll(walletId), "estimate"] }), [client, walletId]);
  const status = useShieldedStatus(walletId, true, active).data;
  const stands = active && status ? `${status.ready} ${status.balance}` : null;
  const quotedOn = useRef(stands);
  useEffect(() => {
    if (stands === null || quotedOn.current === stands) return;
    quotedOn.current = stands;
    requote();
  }, [stands, requote]);
  const formats = useFormats(network, "exact", true);
  const fmt = useRef(formats);
  fmt.current = formats;
  const { address, duffs } = invoice;
  const said = useCallback((e: unknown) => {
    const { credits, duffs, mask } = fmt.current;
    return shieldedErrorText(e, credits, duffs, "send", false, false, false, false, { balance: mask });
  }, []);
  return useMemo(
    () => ({
      giftOrderId: orderId,
      giftProvider: "cardsrelay",
      estimate: async () => {
        try {
          return directEstimate(duffs, await b.shieldedSendQuote(walletId, address, creditsOf(BigInt(duffs))));
        } catch (e) {
          throw new InvoiceRefusal(() => said(e));
        }
      },
      direct: (estimate: DirectEstimate): DirectPayment | null =>
        estimate.directGrant
          ? {
              grant: { ...estimate.directGrant, to: { kind: "shielded", to: address, credits: creditsOf(BigInt(duffs)) } },
              send: (grantId, reviewed, progressId) => outsideShieldedSpend(walletId, () => b.cardsrelayGiftCardPayShielded(walletId, orderId, { address: reviewed.address, duffs: reviewed.amount }, grantId, progressId)).finally(() => {
                shieldedSettled();
                requote();
              }),
              said,
            }
          : null,
      open: noDraft,
      prepare: noDraft,
      createUnsigned: noDraft,
      broadcast: noDraft,
      abandon: nothing,
      close: nothing,
    }),
    [b, walletId, orderId, address, duffs, said, requote],
  );
}
