const PREFIX = "dashpay.home.joinRow.dismissed:";

/** Whether this wallet's phone Home put away the one-line offer to join DashPay. */
export function joinRowDismissed(walletId: string): boolean {
  try {
    return localStorage.getItem(`${PREFIX}${walletId}`) === "1";
  } catch {
    return false;
  }
}

export function dismissJoinRow(walletId: string): void {
  try {
    localStorage.setItem(`${PREFIX}${walletId}`, "1");
  } catch {
    // Restricted storage: the row stays away for this session only.
  }
}

export function forgetJoinRow(walletId: string): void {
  try {
    localStorage.removeItem(`${PREFIX}${walletId}`);
  } catch {
    // Ignore restricted storage contexts.
  }
}
