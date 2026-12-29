import type { NetworkKind } from "../api/generated/types";

/** The length of the Shielded (Orchard) address the engine gives on `network` (dpp `OrchardAddress::to_bech32m_string`):
 * its prefix ("dash" on mainnet, "tdash" on the others), "1", the type byte and 43 address bytes in bech32m (71
 * characters), and the 6-character checksum. */
export function shieldedAddressLength(network: NetworkKind): number {
  return (network === "mainnet" ? "dash" : "tdash").length + 1 + 71 + 6;
}
