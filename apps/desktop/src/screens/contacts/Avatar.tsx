// An avatar (DP2-07 D10, DP4-03 D12): the initials of the name shown on the accent tint, or the
// identity's verified, re-encoded PNG thumbnail when the engine hands one over (DP4-02). Every
// list uses it with the row's identity; the picture scope App provides says whose pictures may
// be read. A picture that fails to load falls back to the initials.

import { useState } from "react";
import { useAvatar } from "../../dashpay/profileQueries";

/** Rows and the chip read the 128 px thumbnail, panes the 256 px one. */
type Size = "row" | "pane" | "chip";

/** Whether an avatar displays its verified base64 PNG rather than falling back to initials. */
export function avatarShowsPicture(shown: string | null, broken: string | null): shown is string {
  return shown !== null && shown.length > 0 && shown !== broken;
}

export function Avatar({
  letters,
  size = "row",
  identity = null,
  own = false,
  walletId,
  avatarKey,
  png,
}: {
  letters: string;
  size?: Size;
  /** Whose picture to show; without one, the initials alone. */
  identity?: string | null;
  /** One of the wallet's own identities (shown with "Load contact pictures" off too). */
  own?: boolean;
  /** Wallet owning `identity`; defaults to the window's PictureScope wallet. */
  walletId?: string;
  /** Stable key of the profile's avatar fields so a profile change drops stale cached data. */
  avatarKey?: string;
  /** A picture to show instead of the identity's (Edit Profile's new one). */
  png?: string | null;
}) {
  const read = useAvatar(png === undefined ? identity : null, size === "pane" ? "large" : "small", own, walletId, avatarKey);
  const shown = png === undefined ? read : png;
  const [broken, setBroken] = useState<string | null>(null);
  const picture = avatarShowsPicture(shown, broken);
  const className = size === "chip" ? "identity-chip-avatar" : `contact-avatar contact-avatar-${size}`;
  // The toolbar chip button carries an explicit aria-label ("Wallet, {name}"). Keeping the avatar's
  // decorative initials in CSS ::before (data-letters) prevents axe-core's WCAG 2.5.3 check from
  // concatenating the initial with the wallet name as visible button text (#1779).
  if (size === "chip" && !picture) {
    return <span className={className} aria-hidden="true" data-letters={letters} />;
  }
  return (
    <span className={className} aria-hidden="true" data-picture={picture ? "" : undefined}>
      {picture ? <img className="contact-avatar-img" src={`data:image/png;base64,${shown}`} alt="" onError={() => setBroken(shown)} /> : letters}
    </span>
  );
}
