import { describe, expect, it } from "vitest";
import { accountOf, accountPath, parseAccount, parsePath } from "./trezorPath";

describe("Trezor account paths", () => {
  it("numbers the accounts of each network from 1", () => {
    expect(accountPath("mainnet", 1)).toBe("m/44'/5'/0'");
    expect(accountPath("testnet", 101)).toBe("m/44'/1'/100'");
    expect(accountOf("mainnet", "m/44'/5'/0'")).toBe(1);
    expect(accountOf("testnet", "m/44'/1'/100'")).toBe(101);
    for (const path of ["m/44'/1'/0'", "m/44'/5'/101'", "m/44'/5'/0", "m/44'/5'/0'/0", "m/44'/5'/00'", "m/0'"]) {
      expect(accountOf("mainnet", path)).toBeNull();
    }
    expect(accountOf("regtest", "m/44'/1'/0'")).toBeNull();
  });

  it("takes accounts 1 to 101 only", () => {
    expect([" 1 ", "7", "101"].map(parseAccount)).toEqual([1, 7, 101]);
    for (const text of ["", "0", "102", "-1", "1.5", "1e1", "0x1", "one"]) expect(parseAccount(text)).toBeNull();
  });

  it("reads the usual ways to write a path and refuses anything else", () => {
    const same = "m/44'/5'/0'";
    for (const text of [same, " 44'/5'/0' ", "M/44h/5H/0h", "m/44’/5’/0’", "m/044'/5'/0'"]) expect(parsePath(text)).toBe(same);
    expect(parsePath("m/0")).toBe("m/0");
    expect(parsePath("m/1'/2/3'/4/5'/2147483647'")).toBe("m/1'/2/3'/4/5'/2147483647'");
    for (const text of ["", "m", "m/", "/44'", "m//0'", "m/0'/", "m/44''", "m/-1", "m/x", "m/2147483648", "m/1/2/3/4/5/6/7", "m/ 1"]) {
      expect(parsePath(text)).toBeNull();
    }
  });
});
