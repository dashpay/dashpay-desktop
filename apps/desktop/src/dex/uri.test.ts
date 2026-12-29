import { describe, expect, it } from "vitest";
import { buildDepositUri } from "./uri";

describe("buildDepositUri", () => {
  it("builds BIP-21 URIs for UTXO chains", () => {
    expect(buildDepositUri({ id: "BTC.BTC", chain: "BTC", decimals: 8 }, "bc1qtest", "0.025")).toBe("bitcoin:bc1qtest?amount=0.025");
    expect(buildDepositUri({ id: "LTC.LTC", chain: "LTC", decimals: 8 }, "ltc1qtest", "1.5")).toBe("litecoin:ltc1qtest?amount=1.5");
    expect(buildDepositUri({ id: "DOGE.DOGE", chain: "DOGE", decimals: 8 }, "DTest", "500")).toBe("dogecoin:DTest?amount=500");
  });

  it("builds EIP-681 URIs for native EVM and ERC-20 transfers", () => {
    expect(buildDepositUri({ id: "ETH.ETH", chain: "ETH", decimals: 18 }, "0x1111111111111111111111111111111111111111", "0.5")).toBe(
      "ethereum:0x1111111111111111111111111111111111111111@1?value=500000000000000000",
    );
    expect(
      buildDepositUri(
        { id: "ARB.USDC-0xaf88d065e77c8cc2239327c5edb3a432268e5831", chain: "ARB", decimals: 6 },
        "0x2222222222222222222222222222222222222222",
        "100.5",
      ),
    ).toBe("ethereum:0xaf88d065e77c8cc2239327c5edb3a432268e5831@42161/transfer?address=0x2222222222222222222222222222222222222222&uint256=100500000");
  });

  it("builds Solana Pay, Cardano, Sui, and falls back to bare address when memo is required", () => {
    expect(buildDepositUri({ id: "SOL.SOL", chain: "SOL", decimals: 9 }, "7xKXtg", "2")).toBe("solana:7xKXtg?amount=2");
    expect(buildDepositUri({ id: "ADA.ADA", chain: "ADA", decimals: 6 }, "addr1test", "50")).toBe("web+cardano:addr1test?amount=50");
    expect(buildDepositUri({ id: "SUI.SUI", chain: "SUI", decimals: 9 }, "0xabc", "1.2")).toBe("sui:pay?receiver=0xabc&amount=1200000000&coinType=0x2%3A%3Asui%3A%3ASUI");
    expect(buildDepositUri({ id: "XRP.XRP", chain: "XRP", decimals: 6 }, "rDeposit", "20", "123456")).toBe("rDeposit");
  });
});
