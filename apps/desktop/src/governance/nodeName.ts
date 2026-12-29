// A voting row's masternode as two parts, so a row can wrap its name and keep its service whole (MG-09 F3).

import type { VotingMasternode } from "../api/generated/types";
import { t } from "../i18n";
import { shortHash, type NodeNames } from "./model";

/** A masternode's label, else "Masternode 1a2b3c4d", and the list's service if it has one: `nodeName`'s parts. */
export function nodeNameParts(n: Pick<VotingMasternode, "proTxHash" | "kind">, names?: NodeNames): { name: string; service: string | null } {
  const known = names?.get(n.proTxHash);
  const name =
    known?.label ?? t(n.kind === "evonode" ? "masternodes.governance.evonodeNamed" : "masternodes.governance.masternodeNamed", { hash: shortHash(n.proTxHash) });
  return { name, service: known?.service ?? null };
}
