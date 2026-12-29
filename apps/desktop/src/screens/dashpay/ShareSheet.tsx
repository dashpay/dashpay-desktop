// Share my username (PRODUCT #4, #12): Add contact's My QR in a sheet, its code large enough to
// scan across a table, under whose it is. The welcome and My Profile open it.

import type { IdentitySummary } from "../../api/generated/types";
import { Sheet } from "../../components/sheet";
import { myQr } from "../../contacts/add";
import { useMyUserLink } from "../../contacts/queries";
import { shareTitle } from "../../dashpay/registration";
import { useT } from "../../i18n";
import { Avatar } from "../contacts/Avatar";
import { MyQrTab } from "../contacts/AddContact";
import type { ReactNode } from "react";
import { useDashPayShell } from "../../api/queries";
import { useCompact } from "../../app/layout";
import { headerModel } from "../../dashpay/profile";
import { MyCode } from "./MyCode";
import { initials } from "../../contacts/model";

export const SHARE_QR_SIZE = 280;

export function useCanShareUsername(walletId: string, main: IdentitySummary | undefined, shareable: boolean) {
  const enabled = shareable && !!main?.mainName;
  const link = useMyUserLink(walletId, main?.identity ?? "", enabled);
  return enabled && myQr(link, main.mainName).kind === "link";
}

/** Whose code the sheet shows: the display name if any, and the username without its "@". */
export interface ShareWho {
  name: string | null;
  username: string;
}

export function ShareSheet({
  walletId,
  identity,
  who,
  testId,
  returnFocus,
  onClose,
}: {
  walletId: string;
  identity: string;
  who: ShareWho | null;
  testId: string;
  returnFocus?: () => HTMLElement | null;
  onClose: () => void;
}) {
  useT();
  const compact = useCompact();
  const letters = who ? initials(who.name ?? who.username) : "";
  const own = (
    <>
      {who && (
        <div className="share-who" data-testid="share-who">
          <Avatar letters={letters} identity={identity} own />
          <span className="share-who-text">
            <span className="share-who-name">{who.name ?? `@${who.username}`}</span>
            {who.name && <span className="share-who-username">@{who.username}</span>}
          </span>
        </div>
      )}
      <MyQrTab walletId={walletId} identity={identity} qrSize={SHARE_QR_SIZE} username={who?.username ?? null} />
    </>
  );
  return (
    <Sheet title={shareTitle()} width="small" testId={testId} returnFocus={returnFocus} onClose={onClose}>
      {/* A phone draws the one "my code" presentation once the shell has the name; a window keeps its own. */}
      {compact ? <PhoneCode walletId={walletId} identity={identity}>{own}</PhoneCode> : own}
    </Sheet>
  );
}

/** The shell hook runs only here, so a window's sheet needs no backend to render. */
function PhoneCode({ walletId, identity, children }: { walletId: string; identity: string; children: ReactNode }) {
  const { main } = useDashPayShell(walletId);
  if (main?.identity !== identity || !headerModel(main).shareable) return <>{children}</>;
  return <MyCode walletId={walletId} main={main} testId="share-my-code" />;
}
