// What a module keeps in memory of a wallet and drops when that wallet is removed: a wallet added again with the
// same id is a restore. Heard from here, so the event bridge loads none of those modules.

const listeners = new Set<(walletId: string) => void>();

export const onWalletRemoved = (forget: (walletId: string) => void) => void listeners.add(forget);

export const walletRemoved = (walletId: string) => {
  for (const forget of listeners) forget(walletId);
};
