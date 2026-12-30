// Pay ▸ To a contact: a user the username search found who is not in the picker and publishes no
// payment address (one who does is paid by username, in the form). Their card says what paying them
// takes, and offers it through Contacts' own actions: send a contact request, accept theirs and pay,
// or pay a contact the search reached first.

import { useEffect, useId, useRef, useState } from "react";
import type { EligibilityName, NetworkInfo } from "../../api/generated/types";
import { DashButton } from "../../components/basics";
import { focusIsLost, Sheet } from "../../components/sheet";
import type { ActionOutcome } from "../../contacts/actions";
import { useKeysFirst } from "../../app/useKeysFirst";
import { useContactActions, useEligibility } from "../../contacts/queries";
import { publicly } from "../../contacts/model";
import { useT } from "../../i18n";
import { useModel } from "../../onboarding/model";
import { GrantSheet, Outcome } from "../tools/common";
import { useActionToast, useRefocus } from "../contacts/afterAction";
import { Avatar } from "../contacts/Avatar";
import { ContactActionTopUp, EnableButton, EnableFailure, SendRequestButton } from "../contacts/RequestButton";
import { foundLine, payeeOf, type Payee } from "./contact";
import type { FoundHit } from "./recipient";

export function FoundUser({
  walletId,
  identity,
  network,
  hit,
  checking = false,
  onRetry,
  backLabel,
  sendLine,
  onPay,
  onBack,
}: {
  walletId: string;
  identity: string;
  network: NetworkInfo;
  hit: FoundHit;
  /** Whether they can be paid by username is still being read: the card says so and offers nothing yet. */
  checking?: boolean;
  /** That read failed: the card says so and offers to read again, before anything else. */
  onRetry?: () => void;
  /** The label of the button that leaves the card, when it is not Change. */
  backLabel?: string;
  /** What the card says beside Send contact request, when it is not that a payment waits on it. */
  sendLine?: string;
  onPay?: (payee: Payee) => void;
  onBack: () => void;
}) {
  const t = useT();
  const actions = useModel(useContactActions(walletId, identity));
  const keysFirst = useKeysFirst(walletId);
  const eligibility = useEligibility(walletId, identity, hit.identity);
  const toast = useActionToast(walletId);
  const payee = payeeOf(publicly(hit));
  // A request sent here is pending at once (or, answering theirs, made them a contact), until an
  // eligibility read after it answers: they may accept meanwhile. A failed read's kept answer may
  // be stale: it shows Try again.
  const [requested, setRequested] = useState<{ answer: EligibilityName; at: number } | null>(null);
  const readSince = requested !== null && !eligibility.isError && eligibility.dataUpdatedAt > requested.at;
  const line = checking || onRetry ? undefined : foundLine(payee.name, hit.relation, {
    data: requested && !readSince ? requested.answer : eligibility.isError ? undefined : eligibility.data,
    failed: !requested && eligibility.isError && !eligibility.isFetching,
  });
  // A request sent shows as the line; a refusal says why under it.
  const failed = actions.outcome?.contact === hit.identity && !actions.outcome.ok ? actions.outcome : null;

  // The card takes focus when it opens, unless the user is in a field; once a request went, focus goes to the line saying so.
  const titleId = useId();
  const lineId = useId();
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (focusIsLost(heading.current)) heading.current?.focus({ preventScroll: true });
  }, []);
  const status = useRef<HTMLDivElement>(null);
  const arm = useRefocus(() => line?.next === "send", () => status.current);
  const sent = (o: ActionOutcome | null) => {
    toast(o, true);
    if (!o?.ok) return;
    setRequested({ answer: o.established ? "alreadyContact" : "pendingOutgoing", at: Date.now() });
    arm("send");
  };

  let button = null;
  switch (line?.next) {
    case "send":
      button = <SendRequestButton key="send" actions={actions} contact={hit.identity} name={payee.name} username={hit.username} size="small" testId="pay-found-send" whyId={lineId} onDone={sent} />;
      break;
    case "pay":
    case "acceptAndPay":
      button = onPay && (
        <DashButton key="pay" variant="filledBlue" size="small" data-testid="pay-found-pay" onClick={() => onPay(payee)}>
          {line.next === "pay" ? t.rich("pay.contact.pay", { name: <span className="verbatim">{payee.name}</span> }) : t("pay.contact.acceptAndPay")}
        </DashButton>
      );
      break;
    case "enable":
      button = <EnableButton key="enable" actions={actions} size="small" testId="pay-found-enable" whyId={lineId} onDone={(o) => toast(o, true)} />;
      break;
    case "retry":
      button = (
        <DashButton key="retry" variant="tintedBlue" size="small" onClick={() => void eligibility.refetch()}>
          {t("pay.contact.retry")}
        </DashButton>
      );
      break;
  }

  return (
    <div className="pay-form pay-found" data-testid="pay-found">
      <section className="pay-card card-l1 pay-payee-card" aria-labelledby={titleId} data-testid="pay-found-card">
        <span className="pay-payee">
          <Avatar letters={payee.letters} size="pane" identity={payee.contact} />
          <span className="pay-payee-names">
            <h2 className="pay-payee-name pay-found-name" id={titleId} tabIndex={-1} ref={heading} data-testid="pay-found-name">
              <bdi>{payee.name}</bdi>
            </h2>
            {payee.sub && <span className="contact-row-username"><bdi>{payee.sub}</bdi></span>}
          </span>
        </span>
        <DashButton variant="tintedBlue" size="small" data-testid="pay-found-back" onClick={onBack}>
          {backLabel ?? t("pay.contact.change")}
        </DashButton>
      </section>
      <div className="contacts-hint card-l1 pay-banner" role="status" ref={status} data-testid="pay-found-status">
        <span id={lineId} data-testid="pay-found-line">{onRetry ? t("dashpay.tips.failed") : line === undefined ? t("pay.contact.checking") : keysFirst && (line.next === "send" || line.next === "enable") ? keysFirst : line.next === "send" && !requested && sendLine ? sendLine : line.text}</span>
        {onRetry ? (
          <DashButton variant="tintedBlue" size="small" data-testid="pay-found-reread" onClick={onRetry}>
            {t("pay.contact.retry")}
          </DashButton>
        ) : button}
      </div>
      <Outcome ok={false} text={failed?.text ?? null} testId="pay-found-outcome" />
      <EnableFailure actions={actions} testId="pay-found-enable-outcome" />
      <GrantSheet grants={actions.grants} />
      <ContactActionTopUp actions={actions} network={network} />
    </div>
  );
}

/** After a payment to a username who is no contact yet: the contact request that makes the next
 * payment a contact's, on the found user's own card. */
export function ContactOffer({ walletId, identity, network, hit, onClose }: { walletId: string; identity: string; network: NetworkInfo; hit: FoundHit; onClose: () => void }) {
  const t = useT();
  return (
    <Sheet title={t("dashpay.tips.offer.title")} width="small" testId="pay-contact-offer" onClose={onClose}>
      <FoundUser walletId={walletId} identity={identity} network={network} hit={hit} backLabel={t("dashpay.tips.offer.later")} sendLine={t("dashpay.tips.offer.text")} onBack={onClose} />
    </Sheet>
  );
}
