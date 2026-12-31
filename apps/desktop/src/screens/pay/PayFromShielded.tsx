import type { TipRecipient } from "../../dashpay/tips";
import { useEffect, useRef, useState } from "react";
import { useKeysFirst } from "../../app/useKeysFirst";
import type { NetworkInfo } from "../../api/generated/types";
import { CREDITS_PER_DUFF, creditsToDuffs } from "../../api/pending";
import { platformHoldText } from "../../api/platformHold";
import { shieldedDuffs, shieldedHold, useBackend, useShieldedEstimate, useShieldedQuote, useShieldedStatus } from "../../api/queries";
import { useT } from "../../i18n";
import { useModel } from "../../onboarding/model";
import { SHIELDED_COPY as C, shieldedErrorText, shieldedFor, type ShieldedRequest } from "../../shielded/flow";
import { sendMax, sendMaxLine } from "../../shielded/sendMax";
import { shieldedSpendsOff } from "../../shielded/spends";
import { shieldedWait } from "../../shielded/syncing";
import { shieldedPayWhy, useFormats } from "../ShieldedSheet";
import { FormField } from "./form";
import { fieldAmount } from "../../format/display";

const MEMO_BYTES = 32;

export const memoTooLong = (memo: string): boolean => new TextEncoder().encode(memo.trim()).length > MEMO_BYTES;

export type ShieldedPayTo = { address: string; route: "shielded" };

export type ShieldedPayRequest = Extract<ShieldedRequest, { kind: "send" }>;

export function shieldedPayRequest(to: ShieldedPayTo, credits: string, memo: string | null): ShieldedPayRequest {
  return { kind: "send", to: to.address, credits, memo };
}

/** A send from Shielded in Pay's form: its quote while the fields are settled, what holds
 * Review back, Max, and Review. `active`: Shielded may pay, picked or left to the wallet; `blocked`: why that row cannot pay. */
export function useShieldedPay({
  walletId, network, tip, fromMax, active, to, coreRecipient, contact, text, duffs, settled, memo, blocked, setAmount,
}: {
  tip?: TipRecipient;
  walletId: string;
  network: NetworkInfo;
  active: boolean;
  fromMax: boolean;
  to: ShieldedPayTo | null;
  coreRecipient: string | null;
  /** The contact Max is of, when a contact is paid. */
  contact?: { identity: string; contact: string } | null;
  /** The amount as typed: a change drops what Max left. */
  text: string;
  duffs: number | null | undefined;
  settled: boolean;
  memo: string;
  blocked: string | null;
  setAmount: (text: string) => void;
}) {
  const t = useT();
  const b = useBackend();
  const flow = shieldedFor(b, walletId);
  useModel(flow);
  const status = useShieldedStatus(walletId, active).data ?? null;
  const estimating = useShieldedEstimate(walletId) !== null;
  const fmt = useFormats(network, "exact", true);
  const spendsOff = shieldedSpendsOff(status);
  // As the old link said it: spends off, then the sync, a move running or unseen, an empty balance; the row's reason last.
  const keysFirst = useKeysFirst(walletId);
  const why = !active ? null : keysFirst ? keysFirst : spendsOff ? blocked : ((status ? shieldedPayWhy(flow, status, estimating) : null) ?? blocked);
  const memoText = to?.route === "shielded" ? memo.trim() : "";
  const longMemo = memoTooLong(memoText);
  const credits = active && to !== null && settled && typeof duffs === "number" && duffs > 0 ? String(BigInt(duffs) * CREDITS_PER_DUFF) : null;
  const request = credits !== null && to !== null && why === null ? shieldedPayRequest(to, credits, null) : null;
  const quote = useShieldedQuote(walletId, request);
  // A refusal is of the balance it was asked for: once that has changed, it is asked again and says nothing meanwhile.
  const basis = status ? `${status.ready} ${status.balance} ${status.unseen}` : null;
  const askedFor = useRef(basis);
  const { isError: refusedNow, refetch: requote } = quote;
  useEffect(() => {
    if (askedFor.current === basis) return;
    askedFor.current = basis;
    if (refusedNow) void requote();
  }, [basis, refusedNow, requote]);
  const refused = request && quote.isError && !quote.isFetching && askedFor.current === basis ? quote.error : null;
  const q = request && quote.data?.kind === "spend" ? quote.data.quote : null;
  const errorText = (e: unknown, max = fromMax) => platformHoldText(e, false) ?? shieldedErrorText(e, fmt.credits, fmt.duffs, "send", shieldedWait(status), false, spendsOff, false, { balance: fmt.mask, needed: max ? fmt.mask : undefined });
  const problem = !active ? null : (why ?? (longMemo ? t("pay.shielded.memoTooLong") : refused !== null ? errorText(refused) : null));

  const target = useRef({ to, coreRecipient, contact });
  target.current = { to, coreRecipient, contact };
  // The text Max filled, for whom and from what balance: Max reads as on only while all three are unchanged.
  const [filled, setFilled] = useState<{ text: string; payee: string | null; available: number | undefined } | null>(null);
  const payee = to?.address ?? contact?.contact ?? coreRecipient;
  const [line] = useState(() =>
    sendMaxLine(async (credits) => {
      const dest = target.current;
      if (dest.to) return b.shieldedSendQuote(walletId, dest.to.address, credits);
      if (dest.contact) {
        const paid = await b.contactPayQuote(walletId, dest.contact.identity, dest.contact.contact, credits, "shielded");
        return { ...paid, totalCredits: String(BigInt(paid.credits) + BigInt(paid.feeCredits)), transitions: 1 };
      }
      const route = await b.sendRouteQuote(walletId, "shielded", dest.coreRecipient!, creditsToDuffs(credits));
      return { credits, totalCredits: route.step1Credits, feeCredits: String(BigInt(route.step1Credits) - BigInt(credits)), grant: route.grant, expectedDuffs: route.amountDuffs, transitions: 1 };
    }),
  );
  useModel(line);
  useEffect(() => () => line.dispose(), [line]);
  useEffect(() => line.set(null), [line, to?.address, contact?.contact, coreRecipient, text]);
  const available = shieldedDuffs(status);
  const hold = shieldedHold(status);
  const maxOn = filled !== null && filled.text === text && filled.payee === payee && filled.available === available;
  // The Max clicked for this text and payee, until its answer is in the field: the line stops maxing a render
  // before the fill lands.
  const [started, setStarted] = useState<{ text: string; payee: string | null } | null>(null);
  const maxing = line.maxing || (started !== null && started.text === text && started.payee === payee);
  // Max's quote is out, or its fill is still settling in the field: the form is being checked.
  const maxPending = maxing || maxOn;

  return {
    flow,
    status,
    problem,
    /** Why Shielded can't pay now, whatever the amount. */
    why,
    /** The quote's refusal, while the amount it was asked for stands. */
    refused,
    incomplete: active && credits === null && why === null && !maxPending,
    maxPending,
    ready: active && q !== null && !quote.isFetching && problem === null,
    // What leaves Shielded on top of the amount, so the amount and fee add up to the total.
    fee: q ? creditsToDuffs(q.feeCredits) : null,
    total: q ? creditsToDuffs(q.totalCredits) : null,
    held: hold ? C.held(fmt.mask ?? fmt.duffs(hold.duffs), hold.count) : null,
    maxError: line.state.kind === "refused" ? errorText(line.state.error, true) : null,
    max: {
      run: () => {
        if (!available) return;
        const run = { text, payee };
        setStarted(run);
        void sendMax(line, available).then((d) => {
          setStarted((s) => (s === run ? null : s));
          if (d === null) return;
          const most = fieldAmount(fmt.shown, d);
          setFilled({ text: most, payee, available });
          setAmount(most);
        });
      },
      disabled: why !== null || payee === null || !available || maxing || flow.running,
      busy: maxing,
      why,
      on: maxOn,
    },
    review: (acceptEarlier: string[]) => {
      if (to !== null && credits !== null && q !== null && problem === null) flow.pay({ ...shieldedPayRequest(to, credits, memoText || null), tip, acceptEarlier }, fromMax);
    },
  };
}

/** The memo of a send to a Shielded address; a Dash address takes none. */
export function ShieldedMemo({ memo, onChange }: { memo: string; onChange: (memo: string) => void }) {
  const t = useT();
  return (
    <FormField label={t("pay.shielded.memo")} hint={t("pay.shielded.memoHint")} error={memoTooLong(memo) ? t("pay.shielded.memoTooLong") : null}>
      {(p) => <input {...p} data-testid="pay-shielded-memo" value={memo} autoComplete="off" onChange={(e) => onChange(e.target.value)} />}
    </FormField>
  );
}
