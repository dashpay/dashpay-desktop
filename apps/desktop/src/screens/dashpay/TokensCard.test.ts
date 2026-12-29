// My Profile's Tokens card (TokensCard.tsx) for each state of the balance read: loading, failed,
// an empty list, and a list with a user-added token, an unproved balance and Discreet Mode.

import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { TokenBalance, TokenInfo } from "../../api/generated/types";
import type { NetworkInfo } from "../../api/generated/types";
import { TokensCard, WalletTokensSheet } from "./TokensCard";

type Read = { data?: TokenBalance[]; isPending: boolean; isError: boolean; isSuccess: boolean };
const read = vi.hoisted(() => ({ current: { isPending: true, isError: false, isSuccess: false } as Read }));
type IdentityRead = { data?: { identity: string; isMain: boolean; mainName: string | null }[]; isError: boolean; isPending: boolean; refetch: () => void };
const identities = vi.hoisted(() => ({ current: { isError: false, isPending: true, refetch: () => undefined } as IdentityRead }));
vi.mock("../../dashpay/identityQueries", () => ({ useIdentityList: () => identities.current }));
vi.mock("../../api/queries", async (original) => ({
  ...(await original<typeof import("../../api/queries")>()),
  useBackend: () => ({ locale: "en" }),
}));
vi.mock("../../dashpay/tokens", async (original) => ({
  ...(await original<typeof import("../../dashpay/tokens")>()),
  useTokenBalances: () => ({ ...read.current, refetch: () => undefined }),
  useTokenHistory: () => ({ isPending: true }),
  useAddToken: () => ({}),
  useRemoveToken: () => ({}),
}));

const info = (tokenId: string, over: Partial<TokenInfo> = {}): TokenInfo => ({
  tokenId,
  contractId: "C" + tokenId,
  position: 0,
  name: "Gem",
  pluralName: "Gems",
  decimals: 8,
  keepsTransferHistory: true,
  hasShieldedPool: false,
  transferable: true,
  source: "default",
  ...over,
});

const bal = (token: TokenInfo, balance: string | null): TokenBalance => ({ tokenId: token.tokenId, source: token.source, token, unreadable: null, shieldedBalance: null, shieldedReserved: "0", balance });

const render = (current: Read, discreet = false) => {
  read.current = current;
  return renderToStaticMarkup(createElement(TokensCard, { walletId: "w", identity: "me", show: { discreet, masked: "•••", date: () => "Nov 1", credits: (c: string) => c } }));
};
const ok = (data: TokenBalance[]): Read => ({ data, isPending: false, isError: false, isSuccess: true });

describe("Tokens card", () => {
  it("says it is checking while the read runs, and offers no add yet", () => {
    const html = render({ isPending: true, isError: false, isSuccess: false });
    expect(html).toContain('data-state="loading"');
    expect(html).toContain("Checking token balances");
    expect(html).toMatch(/data-testid="tokens-add"[^>]*disabled/);
  });

  it("offers a retry when Platform does not answer", () => {
    const html = render({ isPending: false, isError: true, isSuccess: false });
    expect(html).toContain('data-state="error"');
    expect(html).toContain('data-testid="tokens-retry"');
  });

  it("names an empty list in two words", () => {
    const html = render(ok([]));
    expect(html).toContain('data-testid="tokens-empty"');
    expect(html).toContain("No tokens");
    expect(html).not.toContain("Add a token by its ID");
    expect(html).not.toMatch(/data-testid="tokens-add"[^>]*disabled/);
  });

  it("lists each token with its balance by its decimals, marks the unproved", () => {
    const html = render(
      ok([
        bal(info("G"), "1250000000000"),
        bal(info("L", { name: "Loyalty point", decimals: 2, source: "added" }), "4250"),
        bal(info("T", { name: "Ticket", decimals: 0 }), null),
        { tokenId: "X", source: "added", token: null, unreadable: "notFound", shieldedBalance: null, shieldedReserved: "0", balance: null },
      ]),
    );
    expect(html.match(/data-testid="tokens-row"/g)).toHaveLength(4);
    expect(html).toMatch(/data-token="X" data-unreadable="true"[^>]*><span class="tokens-row-name"><bdi>Unknown token<\/bdi>/);
    expect(html).toContain("Can&#x27;t read");
    expect(html).toMatch(/12,500|12\.500|12 500/);
    expect(html).toMatch(/42[.,]5/);
    expect(html).not.toContain("identity-badge");
    expect(html).toMatch(/data-unproved="true"[^>]*>Not checked/);
    expect(html.replace(/<[^>]*>/g, " ")).not.toMatch(/credit/i);
  });

  it("masks every balance in Discreet Mode", () => {
    const html = render(ok([bal(info("G"), "1250000000000")]), true);
    expect(html).toContain("•••");
    expect(html).not.toMatch(/12[,.\s]500/);
  });
});

describe("the wallet's token sheet", () => {
  const NETWORK = { kind: "testnet", dirName: "testnet", unitName: "tDASH" } as NetworkInfo;
  const sheet = (current: IdentityRead) => {
    identities.current = current;
    read.current = ok([]);
    return renderToStaticMarkup(createElement(WalletTokensSheet, { walletId: "w", network: NETWORK, onClose: () => undefined }));
  };

  it("says a failed identity read failed and offers a retry, rather than showing no identities", () => {
    const html = sheet({ isError: true, isPending: false, refetch: () => undefined });
    expect(html).toContain('data-testid="wallet-tokens-identities-error"');
    expect(html).toContain('<p class="form-problem" role="alert">Couldn&#x27;t load your identities.</p>');
    expect(html).toContain('data-testid="wallet-tokens-identities-retry"');
    expect(html).not.toContain('data-testid="profile-tokens"');
  });

  it("keeps identities it already read when a later read fails", () => {
    const html = sheet({ data: [{ identity: "me", isMain: true, mainName: "alice" }], isError: true, isPending: false, refetch: () => undefined });
    expect(html).not.toContain("wallet-tokens-identities-error");
    expect(html).toContain('data-testid="profile-tokens"');
  });
});
