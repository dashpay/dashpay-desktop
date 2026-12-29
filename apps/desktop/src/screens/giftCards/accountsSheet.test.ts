import { describe, expect, it, vi } from "vitest";
import { refreshGiftAccountsOnOpen, type GiftCatalog } from "./GiftCards";
import type { ProviderId } from "./model";

function query<T>(data: T | undefined, isFetching = false) {
  return {
    data,
    isFetching,
    refetch: vi.fn(() => Promise.resolve()),
  };
}

type RefreshInput = Parameters<typeof refreshGiftAccountsOnOpen>[0];

function input(over: Partial<RefreshInput> = {}): RefreshInput {
  return {
    piggySupported: true,
    ctxEnabled: true,
    bitrefillSupported: true,
    cardsrelaySupported: true,
    piggyAccount: query({ kind: "signedOut" }) as unknown as GiftCatalog["piggyAccount"],
    ctxAccount: query({ kind: "signedOut" }) as unknown as GiftCatalog["ctxAccount"],
    bitrefillAccount: query({ kind: "guest", guestEmail: null }) as unknown as GiftCatalog["bitrefillAccount"],
    cardsrelayAccount: query({ kind: "signedOut" }) as unknown as GiftCatalog["cardsrelayAccount"],
    ...over,
  };
}

describe("refreshGiftAccountsOnOpen", () => {
  it("refetches enabled providers in signedIn or canSignIn state once per opening", () => {
    const piggyAccount = query({ kind: "canSignIn", email: "p@example.invalid", autoResume: false });
    const ctxAccount = query({ kind: "canSignIn", email: "c@example.invalid" });
    const bitrefillAccount = query({ kind: "canSignIn", guestEmail: null });
    const cardsrelayAccount = query({ kind: "signedIn", email: "r@example.invalid" });
    const handled = new Set<ProviderId>();
    const waiting = new Set<ProviderId>();
    const state = input({
      piggyAccount: piggyAccount as unknown as GiftCatalog["piggyAccount"],
      ctxAccount: ctxAccount as unknown as GiftCatalog["ctxAccount"],
      bitrefillAccount: bitrefillAccount as unknown as GiftCatalog["bitrefillAccount"],
      cardsrelayAccount: cardsrelayAccount as unknown as GiftCatalog["cardsrelayAccount"],
    });

    refreshGiftAccountsOnOpen(state, handled, waiting);
    refreshGiftAccountsOnOpen(state, handled, waiting);

    expect(piggyAccount.refetch).toHaveBeenCalledTimes(1);
    expect(ctxAccount.refetch).toHaveBeenCalledTimes(1);
    expect(bitrefillAccount.refetch).toHaveBeenCalledTimes(1);
    expect(cardsrelayAccount.refetch).toHaveBeenCalledTimes(1);
  });

  it("retries once when an in-flight read settles into canSignIn, and skips redundant refetch on signedIn", () => {
    const ctxAccount = query<{ kind: "canSignIn" | "signedIn"; email: string }>(undefined, true);
    const bitrefillAccount = query<{ kind: "canSignIn" | "signedIn"; guestEmail: null }>(undefined, true);
    const handled = new Set<ProviderId>();
    const waiting = new Set<ProviderId>();

    refreshGiftAccountsOnOpen(
      input({
        ctxAccount: ctxAccount as unknown as GiftCatalog["ctxAccount"],
        bitrefillAccount: bitrefillAccount as unknown as GiftCatalog["bitrefillAccount"],
      }),
      handled,
      waiting,
    );
    expect(ctxAccount.refetch).not.toHaveBeenCalled();
    expect(bitrefillAccount.refetch).not.toHaveBeenCalled();

    ctxAccount.isFetching = false;
    ctxAccount.data = { kind: "canSignIn", email: "c@example.invalid" };
    bitrefillAccount.isFetching = false;
    bitrefillAccount.data = { kind: "signedIn", guestEmail: null };

    refreshGiftAccountsOnOpen(
      input({
        ctxAccount: ctxAccount as unknown as GiftCatalog["ctxAccount"],
        bitrefillAccount: bitrefillAccount as unknown as GiftCatalog["bitrefillAccount"],
      }),
      handled,
      waiting,
    );
    expect(ctxAccount.refetch).toHaveBeenCalledTimes(1);
    expect(bitrefillAccount.refetch).not.toHaveBeenCalled();

    // A second pass after the retry settles does not loop.
    refreshGiftAccountsOnOpen(
      input({
        ctxAccount: ctxAccount as unknown as GiftCatalog["ctxAccount"],
        bitrefillAccount: bitrefillAccount as unknown as GiftCatalog["bitrefillAccount"],
      }),
      handled,
      waiting,
    );
    expect(ctxAccount.refetch).toHaveBeenCalledTimes(1);
  });

  it("skips signedOut, guest, codeSent, and disabled queries", () => {
    const piggyAccount = query({ kind: "codeSent", email: "p@example.invalid" });
    const ctxAccount = query({ kind: "canSignIn", email: "c@example.invalid" });
    const bitrefillAccount = query({ kind: "guest", guestEmail: null });
    const cardsrelayAccount = query({ kind: "signedOut" });

    refreshGiftAccountsOnOpen(
      input({
        piggyAccount: piggyAccount as unknown as GiftCatalog["piggyAccount"],
        ctxEnabled: false,
        ctxAccount: ctxAccount as unknown as GiftCatalog["ctxAccount"],
        bitrefillAccount: bitrefillAccount as unknown as GiftCatalog["bitrefillAccount"],
        cardsrelayAccount: cardsrelayAccount as unknown as GiftCatalog["cardsrelayAccount"],
      }),
      new Set(),
      new Set(),
    );

    expect(piggyAccount.refetch).not.toHaveBeenCalled();
    expect(ctxAccount.refetch).not.toHaveBeenCalled();
    expect(bitrefillAccount.refetch).not.toHaveBeenCalled();
    expect(cardsrelayAccount.refetch).not.toHaveBeenCalled();
  });
});
