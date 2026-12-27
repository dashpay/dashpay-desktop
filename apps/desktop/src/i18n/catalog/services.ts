import type { Tree } from "../core";

export const services = {
  continue: "Continue",
  swap: {
    title: "Who sees your swap",
    detailsTitle: "Coins, amount and addresses",
    details: "NEAR Intents sees them. When you sell, Maya can too.",
    ipTitle: "Your IP address",
    ip: "Both see it once you continue.",
    publicTitle: "The swap is public",
    public: "Anyone can link your Dash to the other address.",
  },
  giftCards: {
    title: "Who sees your order",
    emailTitle: "Your email",
    email: "Goes to the seller you buy from.",
    orderTitle: "Your order and payment",
    order: "The same seller. Some also get a refund address.",
    ipTitle: "Your IP address",
    // The sheet that asks before gift card sellers are contacted: who sees the IP address, by the sellers chosen.
    ip: "Every seller, even while you browse.",
    ipBitrefill: "Every seller, even while you browse. Bitrefill also sees your country.",
    ipCardsRelay: "Every seller, even while you browse. CardsRelay also sees your country.",
    ipBitrefillCardsRelay: "Every seller, even while you browse. Bitrefill and CardsRelay also see your country.",
    choose: "Choose sellers",
  },
} satisfies Tree;
