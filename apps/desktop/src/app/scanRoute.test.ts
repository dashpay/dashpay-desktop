import { afterEach, describe, expect, it, vi } from "vitest";
import type { LinkRoute } from "../api/generated/types";
import { routeScanned } from "./scanRoute";
import { applyLink } from "./shellBridge";
import { ui } from "./ui";

vi.mock("./shellBridge", async (load) => ({ ...(await load<typeof import("./shellBridge")>()), applyLink: vi.fn() }));

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

function api(route: LinkRoute | null, kind: "core" | "platform" | "invalid" = "invalid") {
  return {
    routeLink: vi.fn(async () => route ?? ({ kind: "rejected", reason: { kind: "notALink" } } as LinkRoute)),
    classifyAddress: vi.fn(async () => ({ kind })) as never,
  };
}

const start = ui.get();
afterEach(() => ui.set(start));

describe("routeScanned", () => {
  it("opens Send filled in from a payment link, its review to follow when it names an amount", async () => {
    const pay: LinkRoute = { kind: "pay", uri: { address: ADDRESS, amount: 10_000_000, label: "Coffee", message: null } as never, username: null };
    expect(await routeScanned(api(pay), "testnet", [`dash:${ADDRESS}?amount=0.1`])).toBeNull();
    expect(ui.get()).toMatchObject({ route: "pay", payReview: true, payPrefill: { address: ADDRESS, amount: 10_000_000, label: "Coffee" } });
  });

  it("opens Send without a review for a link with no amount", async () => {
    const pay: LinkRoute = { kind: "pay", uri: { address: ADDRESS, amount: null, label: null, message: null } as never, username: null };
    await routeScanned(api(pay), "testnet", [`dash:${ADDRESS}`]);
    expect(ui.get()).toMatchObject({ route: "pay", payReview: false, payPrefill: { address: ADDRESS, amount: null } });
  });

  it("opens Send with a bare Dash address", async () => {
    const a = api(null, "core");
    expect(await routeScanned(a, "testnet", [ADDRESS])).toBeNull();
    expect(a.routeLink).not.toHaveBeenCalled();
    expect(ui.get()).toMatchObject({ route: "pay", payPrefill: { address: ADDRESS } });
  });

  it("opens a contact, invitation or app link as the same link opened from outside would", async () => {
    const contact: LinkRoute = { kind: "addContact", identity: "id1", username: "bob" };
    expect(await routeScanned(api(contact), "testnet", ["dashpay://user?du=bob"])).toBeNull();
    expect(applyLink).toHaveBeenCalledWith(contact);
  });

  it("opens another chain's link whole, its swap's review to follow when it names an amount", async () => {
    const doge = "dogecoin:DH5yaieqoZN36fDVciNyRueRGvGLR3mr7L";
    for (const [code, payReview] of [[`${doge}?amount=12.5`, true], [doge, false]] as const) {
      const a = api(null);
      expect(await routeScanned(a, "mainnet", [code])).toBeNull();
      expect(a.routeLink).not.toHaveBeenCalled();
      expect(ui.get()).toMatchObject({ route: "pay", payReview, payPrefill: { address: code } });
    }
  });

  it("says a swap cannot send the tag of a scanned code, and opens nothing", async () => {
    const a = api(null);
    expect(await routeScanned(a, "mainnet", ["ripple:rN7n7otQDd6FczFgLdSqtcsAUxDkw6fzRH?amount=100&dt=104398712"])).toBe(
      "Swaps can't send a tag or memo. Use an address that needs none.",
    );
    expect(a.routeLink).not.toHaveBeenCalled();
    const both = ["rN7n7otQDd6FczFgLdSqtcsAUxDkw6fzRH", "ripple:rN7n7otQDd6FczFgLdSqtcsAUxDkw6fzRH?dt=104398712"];
    expect(await routeScanned(a, "mainnet", both)).toBe("Swaps can't send a tag or memo. Use an address that needs none.");
    const token = "tron:TNPeeaaFB7K9cmo4uQpcU32zGK8G1NYqeL?token=TEkxiTehnzSmSe2XqrBj4w32RUN966rdz8";
    expect(await routeScanned(a, "mainnet", [token])).toBe("Swaps can't send the token this link asks for.");
    expect(ui.get().route).toBe(start.route);
  });

  it("opens the link beside a bare copy of its address, whichever was read first", async () => {
    const address = `0x${"ab".repeat(32)}`;
    const link = `sui:pay?receiver=${address}&amount=2500000&coinType=0xdba34672e30cb065b1f93e3ab55318768fd6fef66c15942c9f7cb846e2f900e7::usdc::USDC`;
    expect(await routeScanned(api(null), "mainnet", [address, link])).toBeNull();
    expect(ui.get().payPrefill?.address).toBe(link);
  });

  it("opens a code for another address beside a refused one or a link, whichever was read first", async () => {
    const [address, other] = ["rN7n7otQDd6FczFgLdSqtcsAUxDkw6fzRH", "r9cZA1mLK5R5Am25ArfXFmqgNwjZgnfk59"];
    for (const texts of [[address, `ripple:${other}?dt=1`], [`ripple:${other}?dt=1`, address], [address, `ripple:${other}?amount=5`]]) {
      ui.set(start);
      expect(await routeScanned(api(null), "mainnet", texts)).toBeNull();
      expect(ui.get().payPrefill?.address).toBe(address);
    }
    ui.set(start);
    await routeScanned(api(null), "mainnet", [`ripple:${other}?amount=5`, address]);
    expect(ui.get().payPrefill?.address).toBe(`ripple:${other}?amount=5`);
  });

  it("says why when no code can be used, and stays where it was", async () => {
    const why = await routeScanned(api(null), "testnet", ["hello there"]);
    expect(why).toBeTruthy();
    expect(ui.get().route).toBe(start.route);
  });
});
