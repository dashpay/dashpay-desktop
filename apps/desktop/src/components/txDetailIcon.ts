import type { TxIcon } from "../format/tx";
import type { UsedIcon } from "./icons";

/** A details sheet's header icon for its row's icon kind: one icon per move, as the row draws it (A-25). */
export const DETAIL_ICON: Record<TxIcon, UsedIcon> = {
  received: "txDetailReceived",
  sent: "txDetailSent",
  internalTransfer: "txInternalTransfer",
  mixing: "txMixing",
  mining: "txMining",
  error: "txDetailError",
};
