import { describe, expect, it } from "vitest";
import { IDENTITY, registered } from "../fixture/dashpay";
import { newShieldedWorld } from "../fixture/shielded";
import { shieldedAddressLength } from "./addressLength";

describe("shieldedAddressLength", () => {
  it("is 82 on mainnet and 83 on testnet, devnet and regtest", () => {
    expect(shieldedAddressLength("mainnet")).toBe(82);
    expect(["testnet", "devnet", "regtest"].map((n) => shieldedAddressLength(n as "testnet"))).toEqual([83, 83, 83]);
  });

  it("matches the fixture's full-length testnet Shielded address", () => {
    expect(registered().tips?.[IDENTITY.bob]?.shielded?.length).toBe(shieldedAddressLength("testnet"));
  });

  it("the main fixture's Shielded address is one character short of a testnet address (82, not 83)", () => {
    expect(newShieldedWorld().address.length).toBe(shieldedAddressLength("testnet") - 1);
  });
});
