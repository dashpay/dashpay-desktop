// The user's own DashPay code, drawn one way wherever a phone shows it (My Profile, Add a contact,
// Share username): who it is, the code in Receive's white tile with the Dash mark in its centre, and
// Share as the one action (Copy link where the device has no share sheet).

import type { ReactNode } from "react";
import type { IdentitySummary } from "../../api/generated/types";
import { device } from "../../app/device";
import { DashButton } from "../../components/basics";
import { CopyDashButton, CopyIconButton } from "../../components/copy";
import { MarkedQrCode, QrPlaceholder } from "../../components/qr";
import { myQr } from "../../contacts/add";
import { useMyUserLink } from "../../contacts/queries";
import { headerModel, PROFILE_COPY } from "../../dashpay/profile";
import { profileAvatarKey } from "../../dashpay/profileQueries";
import { useT } from "../../i18n";
import { Avatar } from "../contacts/Avatar";

const SHARE_GLYPH = (
  <svg className="my-code-share-glyph" viewBox="0 0 20 20" aria-hidden="true">
    <path d="M10 12.5V3M6.5 6.5 10 3l3.5 3.5M6 9H4.5v8h11V9H14" />
  </svg>
);

/** `main`: the identity whose code it is; `contest`: the name it asked for under a vote, if any;
 * `edit`: a quiet control beside the name (My Profile's Edit); `children`: what follows the code. */
export function MyCode({
  walletId,
  main,
  contest = null,
  edit,
  testId = "my-code",
  children,
}: {
  walletId: string;
  main: IdentitySummary;
  contest?: string | null;
  edit?: ReactNode;
  testId?: string;
  children?: ReactNode;
}) {
  const t = useT();
  const h = headerModel(main, contest);
  const link = useMyUserLink(walletId, main.identity, h.shareable);
  const state = myQr(link, main.mainName);
  const shareable = h.shareable && state.kind === "link";
  let code: ReactNode = null;
  if (h.shareable)
    switch (state.kind) {
      case "link":
        code = <MarkedQrCode text={state.link} label={t("contacts.addContact.qrLabel")} testId="add-contact-qr" lowerLevel />;
        break;
      case "loading":
        code = <QrPlaceholder size={240} label={t("contacts.addContact.myQrLoading")} testId="add-contact-qr-loading" />;
        break;
      case "noUsername":
        code = (
          <p className="placeholder-note" data-testid="add-contact-qr-no-username">
            {t("contacts.addContact.noUsername")}
          </p>
        );
        break;
      case "updating":
        code = (
          <p className="placeholder-note" data-testid="add-contact-qr-updating">
            {t("contacts.addContact.usernameUpdating")}{" "}
            <DashButton variant="tintedBlue" size="small" onClick={() => void link.refetch()}>
              {t("contacts.tryAgain")}
            </DashButton>
          </p>
        );
        break;
      case "failed":
        code = (
          <p className="form-problem" role="alert" data-testid="add-contact-qr-error">
            {state.text}
          </p>
        );
    }
  return (
    <section className="my-code" data-testid={testId} aria-label={t("contacts.addContact.qrLabel")}>
      <div className="my-code-who">
        <Avatar letters={h.initials} size="pane" identity={main.identity} own avatarKey={profileAvatarKey(main.profile)} />
        <h2 className="my-code-name verbatim" data-testid="profile-name">
          {h.title}
        </h2>
        {h.title !== h.username && (
          <p className="my-code-username" data-testid="profile-username" data-names={h.names}>
            {h.names === "named" ? <bdi dir="ltr">{h.username}</bdi> : h.username}
          </p>
        )}
        {h.message && <p className="my-code-message">{h.message}</p>}
        {edit && <div className="my-code-edit">{edit}</div>}
      </div>
      {code && <div className={state.kind === "link" || state.kind === "loading" ? "my-code-tile" : "my-code-note"}>{code}</div>}
      {children}
      {shareable &&
        (device.info.capabilities.share ? (
          <div className="my-code-actions">
            <DashButton variant="filledBlue" className="my-code-share" data-testid="my-code-share" onClick={() => void device.share({ title: PROFILE_COPY.share, text: state.link })}>
              {SHARE_GLYPH}
              {PROFILE_COPY.share}
            </DashButton>
            <span className="my-code-copy">
              <CopyIconButton text={state.link} label={t("contacts.addContact.copyLink")} size={22} testId="my-code-copy-icon" />
            </span>
          </div>
        ) : (
          <CopyDashButton variant="filledBlue" className="my-code-share" data-testid="my-code-copy" text={state.link}>
            {t("contacts.addContact.copyLink")}
          </CopyDashButton>
        ))}
    </section>
  );
}
