// Governance data turned off by its user, per network (Settings ▸ Advanced's switch). Kept on the device: the
// engine's own setting reads the same off whether the user chose it or never turned it on.

/** The person turned governance data off on this network themselves (Settings ▸ Advanced): it stays off
 * until they turn it on. The engine's own setting cannot tell that from never set. */
const offKey = (network: string) => `dw-governance-off:${network}`;
export function governanceTurnedOff(network: string): boolean {
  try {
    return localStorage.getItem(offKey(network)) === "1";
  } catch {
    return false;
  }
}
export function rememberTurnedOff(network: string, off: boolean) {
  try {
    if (off) localStorage.setItem(offKey(network), "1");
    else localStorage.removeItem(offKey(network));
  } catch {
    // Not kept: governance data comes back on the next time Masternodes opens.
  }
}
