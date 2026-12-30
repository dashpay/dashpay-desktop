import { expect, it } from "vitest";
import { withAbandoned } from "./EarlierPayment";

const one = (txid: string, over: Partial<{ duffs: number | null; to: string | null; arrived: boolean }> = {}) => ({ txid, duffs: 5, to: "yAddress", arrived: false, ...over });

it("lists an abandoned payment once, with the address it pays", () => {
  const shield = { txid: "s", duffs: 1, state: "finish" as const };
  const listed = { txid: "a", duffs: 5, state: "warn" as const };
  expect(withAbandoned([shield, listed], [one("a"), one("b", { to: null, arrived: true })])).toEqual([
    { ...shield, to: undefined },
    { ...listed, to: "yAddress" },
    { txid: "b", duffs: 5, state: "arrived", to: null },
  ]);
});

it("leaves out one whose coin the Dash wallet's payment spends, and keeps the others", () => {
  const listed = { txid: "a", duffs: 5, state: "warn" as const };
  expect(withAbandoned([listed], [one("a"), one("b")], [one("b")]).map((p) => p.txid)).toEqual(["b"]);
  expect(withAbandoned([listed], [one("a"), one("b")]).map((p) => p.txid)).toEqual(["a", "b"]);
});
