// The contact-request card's own actions, shared by Add contact's card and Pay's found user:
// Send Contact Request and Enable through `ContactActions`, and Enable's refusal.

import { DashButton } from "../../components/basics";
import type { NetworkInfo } from "../../api/generated/types";
import { useKeysFirst } from "../../app/useKeysFirst";
import type { ActionOutcome, ContactActions } from "../../contacts/actions";
import { useT } from "../../i18n";
import { useModel } from "../../onboarding/model";
import { IdentityTopUp } from "../dashpay/TopUpSheet";
import { Outcome } from "../tools/common";

type Size = "small" | "medium";

export function SendRequestButton({
  actions,
  contact,
  name,
  scan = null,
  username = null,
  size,
  testId,
  whyId,
  onDone,
}: {
  actions: ContactActions | null;
  contact: string;
  name: string;
  scan?: string | null;
  /** The name the user found them by, which the contact shows from then on. */
  username?: string | null;
  size?: Size;
  testId: string;
  /** The line that already says why it is off. */
  whyId?: string;
  onDone: (o: ActionOutcome | null) => void;
}) {
  const t = useT();
  const keysFirst = useKeysFirst(actions?.walletId ?? "");
  return (
    <DashButton variant="filledBlue" size={size} data-testid={testId} disabled={!actions || actions.busy || keysFirst !== null} why={keysFirst} whyId={whyId} onClick={() => void actions?.send(contact, name, scan, username).then(onDone)}>
      {actions?.isRunning("send", contact) ? t("contacts.request.sending") : t("contacts.request.send")}
    </DashButton>
  );
}

export function EnableButton({ actions, size, testId, whyId, onDone }: { actions: ContactActions | null; size?: Size; testId: string; whyId?: string; onDone: (o: ActionOutcome | null) => void }) {
  const t = useT();
  const keysFirst = useKeysFirst(actions?.walletId ?? "");
  return (
    <DashButton variant="tintedBlue" size={size} data-testid={testId} disabled={!actions || actions.busy || keysFirst !== null} why={keysFirst} whyId={whyId} onClick={() => void actions?.enable().then(onDone)}>
      {actions?.isRunning("enable", null) ? t("contacts.enable.busy") : t("contacts.enable.button")}
    </DashButton>
  );
}

/** Enable's refusal; its success shows as the card's next step (Send). */
export function EnableFailure({ actions, testId }: { actions: ContactActions | null; testId: string }) {
  const o = actions?.outcome?.kind === "enable" && !actions.outcome.ok ? actions.outcome : null;
  return o && <Outcome ok={false} text={o.text} testId={testId} />;
}

export function ContactActionTopUp({ actions, network }: { actions: ContactActions; network: NetworkInfo }) {
  const { walletId, identity, shortfall } = useModel(actions);
  if (shortfall === null) return null;
  return <IdentityTopUp walletId={walletId} identity={identity} network={network} shortfall={shortfall} onClose={() => actions.dismissTopUp()} />;
}
