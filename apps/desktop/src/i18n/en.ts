// English, the source catalog (MP-14), one file under ./catalog per screen area; `{name}` is a placeholder,
// `<tag>…</tag>` rich text, and `{ one, other }` a plural chosen by `count`. The terms in
// ./glossary.md keep their meaning in every language. docs/design/LOCALIZATION.md says how to add one.

import type { Tree } from "./core";
import { accounts } from "./catalog/accounts";
import { activity } from "./catalog/activity";
import { app } from "./catalog/app";
import { coinjoin } from "./catalog/coinjoin";
import { coins } from "./catalog/coins";
import { common } from "./catalog/common";
import { components } from "./catalog/components";
import { contacts } from "./catalog/contacts";
import { dashpay } from "./catalog/dashpay";
import { dex } from "./catalog/dex";
import { errors } from "./catalog/errors";
import { explore } from "./catalog/explore";
import { giftCards } from "./catalog/giftCards";
import { home } from "./catalog/home";
import { lock } from "./catalog/lock";
import { marketplace } from "./catalog/marketplace";
import { masternodes } from "./catalog/masternodes";
import { native } from "./catalog/native";
import { network } from "./catalog/network";
import { notifications } from "./catalog/notifications";
import { onboarding } from "./catalog/onboarding";
import { pay } from "./catalog/pay";
import { platform } from "./catalog/platform";
import { rates } from "./catalog/rates";
import { receive } from "./catalog/receive";
import { routes } from "./catalog/routes";
import { services } from "./catalog/services";
import { settings } from "./catalog/settings";
import { shell } from "./catalog/shell";
import { signing } from "./catalog/signing";
import { storeUpgrade } from "./catalog/storeUpgrade";
import { tokens } from "./catalog/tokens";
import { tools } from "./catalog/tools";
import { transfer } from "./catalog/transfer";
import { walletconnect } from "./catalog/walletconnect";

export const en = {
  common,
  errors,
  routes,
  shell,
  lock,
  network,
  rates,
  settings,
  components,
  app,
  storeUpgrade,
  onboarding,
  dex,
  giftCards,
  services,
  explore,
  walletconnect,
  home,
  accounts,
  activity,
  receive,
  pay,
  coins,
  platform,
  signing,
  contacts,
  dashpay,
  coinjoin,
  notifications,
  marketplace,
  tokens,
  masternodes,
  tools,
  transfer,
  native,
} as const satisfies Tree;
