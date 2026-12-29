// The own profile at the top of a window's Contacts: who the user is here, and the way to My
// profile, where they add usernames (or choose a first one) and edit the profile. A phone opens My
// profile from its top bar's avatar and More's card instead.

import { useId } from "react";
import { useDashPayShell } from "../../api/queries";
import { navigate } from "../../app/ui";
import { VectorIcon } from "../../components/icons/vector";
import { canAddUsername, headerModel } from "../../dashpay/profile";
import { profileAvatarKey } from "../../dashpay/profileQueries";
import { useT } from "../../i18n";
import { Avatar } from "./Avatar";

export function MyCard({ walletId, identity }: { walletId: string; identity: string }) {
  const t = useT();
  const titleId = useId();
  const { status, main } = useDashPayShell(walletId);
  if (!main || main.identity !== identity) return null;
  const contest = status?.kind === "contestPending" ? status.label : null;
  const h = headerModel(main, contest);
  const named = h.names === "named";
  const action = h.names === "none" && contest === null ? "contacts.me.chooseName" : canAddUsername(main) ? "contacts.me.manage" : null;
  return (
    <section className="tx-group card-l1 ph-section contacts-me" aria-labelledby={titleId} data-testid="contacts-me">
      <h2 className="contacts-group-title ph-group-title" id={titleId}>
        {t("contacts.me.title")}
      </h2>
      <ul className="tx-group-rows ph-group">
        <li>
          <button type="button" className="contact-row tx-row ph-row" data-testid="contacts-me-open" onClick={() => navigate("profile")}>
            <Avatar letters={h.initials} identity={main.identity} own avatarKey={profileAvatarKey(main.profile)} />
            <span className="contact-row-body ph-stack">
              <span className="contact-row-text tx-row-text">
                <span className="contact-row-name tx-row-title verbatim" data-testid="contacts-me-name">
                  {h.title}
                </span>
                {h.title !== h.username && (
                  <span className="contact-row-username" data-testid="contacts-me-username">
                    {named ? <bdi dir="ltr">{h.username}</bdi> : h.username}
                  </span>
                )}
              </span>
              <span className="contact-row-trailing">
                {action && (
                  <span className="contact-row-note contacts-me-action" data-testid="contacts-me-action">
                    {t(action)}
                  </span>
                )}
              </span>
            </span>
            <VectorIcon name="chevronRight" size={16} className="contacts-me-chevron" />
          </button>
        </li>
      </ul>
    </section>
  );
}
