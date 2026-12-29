// Choices Spend & buy remembers per network on this device. The directory downloads by itself the
// first time the page opens; someone who deleted it is not given it back unasked. Gift card
// providers turn on by themselves only on a network where nobody chose them yet.

const key = (net: string) => `dw.explore.removed.${net}`;

export function exploreRemoved(net: string): boolean {
  try {
    return localStorage.getItem(key(net)) === "1";
  } catch {
    return false;
  }
}

export function setExploreRemoved(net: string, removed: boolean) {
  try {
    if (removed) localStorage.setItem(key(net), "1");
    else localStorage.removeItem(key(net));
  } catch {
    // Without storage the directory simply downloads again next time.
  }
}

/** Networks whose directory was checked this app run (Spend & buy checks once per run). */
export const checkedThisRun = new Set<string>();

const giftKey = (net: string) => `dw.giftCards.decided.${net}`;

/** Whether gift card providers were ever set on this network, by the Gift cards tab turning them
 * on or by a choice in Settings: only an undecided network gets them turned on by themselves. */
export function giftCardsDecided(net: string): boolean {
  try {
    return localStorage.getItem(giftKey(net)) === "1";
  } catch {
    return false;
  }
}

export function setGiftCardsDecided(net: string) {
  try {
    localStorage.setItem(giftKey(net), "1");
  } catch {
    // Without storage the providers may turn on again on a later visit.
  }
}
