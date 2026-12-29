const PREFIX = "dashpay.home.unconfirmedPayment.hidden:";

const hiddenHere = new Set<string>();

const key = (walletId: string, txid: string) => `${PREFIX}${walletId}:${txid}`;

/** Whether the user hid Home's line about this unconfirmed payment on this device. Only the line: the payment
 * stays open in the transfers and in its details, with what each of them holds back. */
export function paymentLineHidden(walletId: string, txid: string): boolean {
  if (hiddenHere.has(key(walletId, txid))) return true;
  try {
    return localStorage.getItem(key(walletId, txid)) === "1";
  } catch {
    return false;
  }
}

/** Forgets what was hidden of `walletId`, once it has been removed or wiped. */
export function forgetHiddenPayments(walletId: string, storageKeys: readonly string[]): void {
  const own = `${PREFIX}${walletId}:`;
  for (const k of [...hiddenHere]) if (k.startsWith(own)) hiddenHere.delete(k);
  try {
    for (const k of storageKeys) if (k.startsWith(own)) localStorage.removeItem(k);
  } catch {
    // Ignore restricted storage contexts.
  }
}

export function hidePaymentLine(walletId: string, txid: string): void {
  hiddenHere.add(key(walletId, txid));
  try {
    localStorage.setItem(key(walletId, txid), "1");
  } catch {
    // Restricted storage: the line stays away for this session only.
  }
}
