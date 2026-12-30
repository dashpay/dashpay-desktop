/** What My gift cards knows of the seller of a card asked for by its payment in Activity. */
export interface AskedSeller {
  /** Turned on in Settings. */
  on: boolean;
  /** The user agreed to it. */
  agreed: boolean;
  account: "reading" | "signedIn" | "signedOut";
  /** The last read of its orders succeeded: a failed one says nothing about the card. */
  ordersRead: boolean;
}

/** The next step to a card asked for: open it, wait (for the user's answer or a read), have them sign in to its seller,
 * or say why it can't be shown: the seller is off, or its orders were read and lack it. `found`: its order is in the
 * list, however long the other sellers take. */
export function askedCard(found: boolean, seller: AskedSeller): "open" | "wait" | "signIn" | "off" | "missing" {
  if (found) return "open";
  if (!seller.on) return "off";
  if (!seller.agreed || seller.account === "reading") return "wait";
  if (seller.account === "signedOut") return "signIn";
  return seller.ordersRead ? "missing" : "wait";
}
