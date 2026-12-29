// The token send review: a Shielded transfer's fee reads in the user's Dash unit, never as a raw
// fee number; Confirm waits for the fee and for a send in flight.

import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { NetworkInfo, ShieldedSpendQuote, TokenInfo } from "../../api/generated/types";
import { feeInDash } from "../../dashpay/tokens";
import { display } from "../../format/display";
import { TokenSendReview } from "./TokenSendSheet";

const NETWORK = { kind: "testnet", dirName: "testnet", unitName: "tDASH" } as NetworkInfo;
const token: TokenInfo = {
  tokenId: "GEMtokenFixture1111111111111111111111111111",
  contractId: "CGEMtokenFixture111111111111111111111111111",
  position: 0,
  name: "Gem",
  pluralName: "Gems",
  decimals: 8,
  keepsTransferHistory: true,
  hasShieldedPool: true,
  transferable: true,
  source: "default",
};
const quote: ShieldedSpendQuote = { credits: "0", feeCredits: "12345000", totalCredits: "12345000" } as ShieldedSpendQuote;

const render = (over: { quote?: ShieldedSpendQuote | null; busy?: boolean; stale?: boolean; error?: string | null; unit?: "dash" | "milliDash"; discreet?: boolean; source?: "shielded" | "identity"; identity?: string | null } = {}) => {
  const shown = display({ unit: over.unit ?? "dash", decimalDigits: 2 }, NETWORK);
  const show = { discreet: false, masked: shown.masked(), date: () => "", credits: feeInDash(shown, over.discreet ?? false) };
  return renderToStaticMarkup(
    createElement(TokenSendReview, {
      token,
      source: over.source ?? "shielded",
      identity: over.identity === undefined ? (over.source === "identity" ? "4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF" : null) : over.identity,
      recipient: "tdash1recipient",
      amount: "1.5",
      note: null,
      quote: over.quote === undefined ? quote : over.quote,
      error: over.error ?? null,
      busy: over.busy ?? false,
      stale: over.stale,
      show,
      onBack: () => undefined,
      onConfirm: () => undefined,
    }),
  );
};
const text = (html: string) => html.replace(/<[^>]*>/g, " ");
const fee = (html: string) => text(html.match(/data-testid="token-send-fee".*?<\/dd>/)![0]);

describe("the token send review", () => {
  it("shows the Shielded fee in Dash", () => {
    const html = render();
    expect(fee(html)).toContain("0.00012345 tDASH");
    expect(fee(html)).not.toContain("12345000");
    expect(fee(html)).not.toMatch(/12,345,000|12\.345\.000/);
    expect(text(html)).not.toMatch(/credit/i);
  });

  it("shows an identity transfer's maximum fee in Dash", () => {
    const html = render({ source: "identity", quote: null });
    expect(fee(html)).toContain("0.003 tDASH");
    expect(text(html)).toContain("Maximum fee");
    expect(text(html)).not.toMatch(/credit/i);
    expect(html).not.toMatch(/data-testid="token-send-confirm"[^>]*disabled/);
  });

  it("follows the display unit and Discreet Mode", () => {
    expect(fee(render({ unit: "milliDash" }))).toContain("0.12345 mtDASH");
    const masked = fee(render({ discreet: true }));
    expect(masked).not.toMatch(/\d/);
  });

  it("holds Confirm until the fee is known and while a send runs", () => {
    expect(render({ quote: null })).toMatch(/data-testid="token-send-confirm"[^>]*disabled/);
    expect(render({ busy: true })).toMatch(/data-testid="token-send-confirm"[^>]*disabled/);
    expect(render()).not.toMatch(/data-testid="token-send-confirm"[^>]*disabled/);
  });

  it("shows the source and, for an Identity transfer, the sending identity", () => {
    const shielded = render({ source: "shielded" });
    expect(shielded).toContain('data-testid="token-send-source-review"');
    expect(text(shielded.match(/data-testid="token-send-source-review".*?<\/dd>/)![0])).toContain("Shielded");
    expect(shielded).not.toContain('data-testid="token-send-identity-review"');

    const identity = render({ source: "identity", quote: null, identity: "4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF" });
    expect(identity).toContain('data-testid="token-send-source-review"');
    expect(text(identity.match(/data-testid="token-send-source-review".*?<\/dd>/)![0])).toContain("Identity");
    expect(identity).toContain('data-testid="token-send-identity-review"');
    expect(identity).toContain("4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF");
  });

  it("keeps a refusal in view but offers no new Confirm once the token's row is gone or unreadable", () => {
    const html = render({ stale: true, error: "The transfer was refused." });
    expect(html).toMatch(/data-testid="token-send-confirm"[^>]*disabled/);
    expect(text(html.match(/data-testid="token-send-error".*?<\/p>/)![0])).toContain("The transfer was refused.");
    expect(html).not.toMatch(/<button(?![^>]*token-send-confirm)[^>]*disabled/);
    expect(text(render({ stale: true, busy: true }))).toContain("Sending…");
  });
});
