import { describe, expect, it, vi } from "vitest";
import type { LinkRoute } from "../api/generated/types";
import { paymentOf } from "./lockScan";

const ADDR = "yfixtureAddressNotRealxxxxxxxxxxxx";

function backend(route: Partial<LinkRoute> & { kind: LinkRoute["kind"] }, kind = "core") {
  return {
    routeLink: vi.fn(async () => route as LinkRoute),
    classifyAddress: vi.fn(async () => ({ kind }) as Awaited<ReturnType<import("../api/backend").Backend["classifyAddress"]>>),
  };
}

describe("scan to pay on the lock screen", () => {
  it("takes a dash: link's payment as Pay's prefill", async () => {
    const b = backend({ kind: "pay", uri: { address: ADDR, amount: 150_000, label: "Cafe", message: null }, username: null } as unknown as LinkRoute);
    expect(await paymentOf(b, "testnet", [`dash:${ADDR}?amount=0.0015`])).toEqual({
      kind: "pay",
      prefill: { address: ADDR, amount: 150_000, label: "Cafe", message: null, username: null },
    });
    expect(b.routeLink).toHaveBeenCalledWith("testnet", `dash:${ADDR}?amount=0.0015`);
  });

  it("takes a payment request link as a request", async () => {
    const request = { fixture: "request" };
    const b = backend({ kind: "paymentRequest", request } as unknown as LinkRoute);
    expect(await paymentOf(b, "testnet", ["pay:https://example.invalid/r"])).toEqual({ kind: "request", request });
  });

  it("takes a bare address the wallet's network reads as one", async () => {
    const b = backend({ kind: "pay" } as LinkRoute, "core");
    expect(await paymentOf(b, "testnet", [` ${ADDR} `])).toEqual({ kind: "pay", prefill: { address: ADDR, amount: null, label: null, message: null, username: null, memo: null } });
  });

  it("takes another chain's link whole, and its bare address, but not one a swap can't pay", async () => {
    const b = backend({ kind: "pay" } as LinkRoute, "invalid");
    for (const code of ["BITCOIN:BC1QW508D6QEJXTDG4Y5R3ZARVARY0C5XW7KV8F3T4?AMOUNT=0.0001", "DH5yaieqoZN36fDVciNyRueRGvGLR3mr7L"]) {
      expect(await paymentOf(b, "mainnet", [code])).toEqual({ kind: "pay", prefill: { address: code, amount: null, label: null, message: null, username: null, memo: null } });
    }
    expect(await paymentOf(b, "mainnet", ["ripple:rN7n7otQDd6FczFgLdSqtcsAUxDkw6fzRH?amount=5&dt=7"])).toEqual({ kind: "none" });
    expect(b.routeLink).not.toHaveBeenCalled();
  });

  it("never routes another kind of link, and says none for it", async () => {
    const b = backend({ kind: "pay" } as LinkRoute);
    for (const code of ["https://example.invalid", "dashwallet:invite?x=1", "mailto:a@b.c", "wc:abc@2"]) {
      expect(await paymentOf(b, "testnet", [code])).toEqual({ kind: "none" });
    }
    expect(b.routeLink).not.toHaveBeenCalled();
    expect(b.classifyAddress).not.toHaveBeenCalled();
  });

  it("says none for a dash: link that is not a payment, text that is no address, and what fails to parse", async () => {
    expect(await paymentOf(backend({ kind: "contact" } as unknown as LinkRoute), "testnet", ["dash:contact?u=x"])).toEqual({ kind: "none" });
    expect(await paymentOf(backend({ kind: "pay" } as LinkRoute, "invalid"), "testnet", ["hello"])).toEqual({ kind: "none" });
    const failing = { routeLink: vi.fn(async () => Promise.reject(new Error("bad"))), classifyAddress: vi.fn(async () => Promise.reject(new Error("bad"))) };
    expect(await paymentOf(failing, "testnet", ["dash:???", "zzz"])).toEqual({ kind: "none" });
    expect(await paymentOf(failing, "testnet", ["", "x".repeat(5000)])).toEqual({ kind: "none" });
  });

  it("takes the first code that is a payment when a frame holds several", async () => {
    const b = backend({ kind: "pay" } as LinkRoute, "core");
    b.classifyAddress.mockResolvedValueOnce({ kind: "invalid" } as never);
    expect((await paymentOf(b, "testnet", ["not-one", ADDR])).kind).toBe("pay");
  });
});
