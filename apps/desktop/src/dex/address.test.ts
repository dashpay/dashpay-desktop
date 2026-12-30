import { describe, expect, it } from "vitest";
import { asksExactly, carriesMemo, chainUsesMemo, detectExternalCrypto, linkRefusal, payableAmong, validateDexAddress } from "./address";
import { buildDepositUri } from "./uri";

describe("detectExternalCrypto", () => {
  it("never matches Dash addresses, Dash URIs, or plain usernames", () => {
    expect(detectExternalCrypto("Xj1x4W7mX7a9f3vG2h5k8n2p4q6r8s1t2u")).toBeNull();
    expect(detectExternalCrypto("7X5a9f3vG2h5k8n2p4q6r8s1t2u3v4w5x6")).toBeNull();
    expect(detectExternalCrypto("yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf")).toBeNull();
    expect(detectExternalCrypto("8NPbcFfabtNmmxKdGwhHomdYfVs6gikbPf")).toBeNull();
    expect(detectExternalCrypto("dash:Xj1x4W7mX7a9f3vG2h5k8n2p4q6r8s1t2u?amount=1.5")).toBeNull();
    expect(detectExternalCrypto("pay:yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf")).toBeNull();
    expect(detectExternalCrypto("dashpay://user?id=fixture&username=bob")).toBeNull();
    expect(detectExternalCrypto("alice")).toBeNull();
    expect(detectExternalCrypto("@bob")).toBeNull();
    expect(detectExternalCrypto("tdash1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq9f8e7d")).toBeNull();
  });

  it("detects Bitcoin addresses and BIP-21 URIs", () => {
    const segwit = detectExternalCrypto("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    expect(segwit).toMatchObject({ chain: "BTC", symbol: "BTC", assetId: "BTC.BTC", address: "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4" });

    const legacy = detectExternalCrypto("1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa");
    expect(legacy).toMatchObject({ chain: "BTC", assetId: "BTC.BTC" });

    const uri = detectExternalCrypto("bitcoin:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4?amount=0.015");
    expect(uri).toMatchObject({
      chain: "BTC",
      assetId: "BTC.BTC",
      address: "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4",
      externalAmount: "0.015",
    });
  });

  it("detects EVM addresses and EIP-681 URIs with chain IDs", () => {
    const bare = detectExternalCrypto("0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045");
    expect(bare).toMatchObject({ chain: "ETH", isEvm: true, assetId: "ETH.ETH" });
    expect(bare!.evmChoices.length).toBeGreaterThan(5);

    const arb = detectExternalCrypto("ethereum:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045@42161?value=500000000000000000");
    expect(arb).toMatchObject({
      chain: "ARB",
      chainName: "Arbitrum",
      assetId: "ARB.ETH",
      address: "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045",
      externalAmount: "0.5",
    });

    // Omitting chainId defaults to Ethereum mainnet; an explicit unsupported chainId (e.g. Sepolia 11155111) is rejected.
    expect(
      detectExternalCrypto("ethereum:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045?value=500000000000000000"),
    ).toMatchObject({ chain: "ETH", assetId: "ETH.ETH", externalAmount: "0.5" });
    expect(
      detectExternalCrypto("ethereum:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045@11155111?value=500000000000000000"),
    ).toBeNull();
  });

  it("reads a code all in capitals, amount and all, and writes its address in small letters", () => {
    expect(detectExternalCrypto("BITCOIN:BC1QW508D6QEJXTDG4Y5R3ZARVARY0C5XW7KV8F3T4?AMOUNT=0.0001&LABEL=SHOP")).toMatchObject({
      assetId: "BTC.BTC", address: "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4", externalAmount: "0.0001",
    });
    expect(detectExternalCrypto("BITCOINCASH:QPM2QSZNHKS23Z7629MMS6S4CWEF74VCWVY22GDX6A?AMOUNT=2")).toMatchObject({
      address: "bitcoincash:qpm2qsznhks23z7629mms6s4cwef74vcwvy22gdx6a", externalAmount: "2",
    });
    // Letter case is part of these.
    expect(detectExternalCrypto("DOGECOIN:DH5yaieqoZN36fDVciNyRueRGvGLR3mr7L?Amount=12.50000000")).toMatchObject({
      address: "DH5yaieqoZN36fDVciNyRueRGvGLR3mr7L", externalAmount: "12.5",
    });
  });

  it("reads an amount digit for digit, however it is written", () => {
    const btc = (query: string) => detectExternalCrypto(`bitcoin:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4?${query}`)?.externalAmount;
    expect(btc("label=x&amp;amount=0.0001")).toBe("0.0001");
    expect(btc("amount=5e-7")).toBe("0.0000005");
    expect(btc("amount=0.000100000000")).toBe("0.0001");
    expect(btc("amount=.5")).toBe("0.5");
    expect(btc("amount=20999999.97690000")).toBe("20999999.9769");
    for (const none of ["amount=0", "amount=0.0e5", "amount=-1", "amount=1,5", "amount=.", "amount=5.", "amount=", "amount=1e999", "amount=0x10", "amount=1&AMOUNT=2", `amount=0.${"0".repeat(200)}1`]) expect(btc(none), none).toBeNull();

    const eth = (query: string) => detectExternalCrypto(`ethereum:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045@1?${query}`)?.externalAmount;
    expect(eth("value=1.23456789012e18")).toBe("1.23456789012");
    expect(eth("value=1234567890123456789")).toBe("1.234567890123456789");
    expect(eth("value=2e21")).toBe("2000");
    expect(eth("value=1e018")).toBe("1");
    expect(eth("value=1")).toBe("0.000000000000000001");
    expect(eth("value=1.5")).toBeNull();
    expect(eth("value=5e17&amount=0.50")).toBe("0.5");
    expect(eth("value=5e17&amount=0.5000000000000001")).toBeNull();
    expect(eth("value=0&amount=1")).toBeNull();

    const ton = (amount: string) => detectExternalCrypto(`ton://transfer/EQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAM9c?amount=${amount}`)?.externalAmount;
    expect([ton("1500000000"), ton("1.5e9"), ton("1e9"), ton("1.5"), ton("1.")]).toEqual(["1.5", "1.5", "1", "1.5", null]);
  });

  it("knows a link that leaves nothing to choose", () => {
    const exact = (code: string) => asksExactly(detectExternalCrypto(code)!);
    const evm = "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045";
    expect(exact("dogecoin:DH5yaieqoZN36fDVciNyRueRGvGLR3mr7L?amount=12.5")).toBe(true);
    expect(exact("dogecoin:DH5yaieqoZN36fDVciNyRueRGvGLR3mr7L")).toBe(false);
    expect(exact(`ethereum:${evm}@1?value=5e17`)).toBe(true);
    expect(exact(`ethereum:${evm}?value=5e17`)).toBe(false);
  });

  it("hands off a known token request as that token, never as the native coin", () => {
    const merchant = "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045";
    const usdt = detectExternalCrypto(
      `ethereum:0xdAC17F958D2ee523a2206206994597C13D831ec7@1/transfer?address=${merchant}&uint256=2500000`,
    );
    expect(usdt).toMatchObject({
      chain: "ETH",
      symbol: "USDT",
      assetId: "ETH.USDT-0XDAC17F958D2EE523A2206206994597C13D831EC7",
      address: merchant,
      externalAmount: "2.5",
      isEvm: false,
    });
    expect(detectExternalCrypto(`ethereum:0xaf88d065e77c8cC2239327C5EDb3A432268e5831@42161/transfer?address=${merchant}`))
      .toMatchObject({ chain: "ARB", symbol: "USDC", assetId: "ARB.USDC-0XAF88D065E77C8CC2239327C5EDB3A432268E5831" });

    const usdc = detectExternalCrypto(
      "solana:7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU?amount=1&spl-token=EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v",
    );
    expect(usdc).toMatchObject({
      chain: "SOL",
      symbol: "USDC",
      assetId: "SOL.USDC-EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v",
      address: "7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU",
      externalAmount: "1",
    });
    expect(
      detectExternalCrypto("solana:7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU?spl-token=Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB"),
    ).toMatchObject({ symbol: "USDT", assetId: "SOL.USDT-Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB" });
  });

  it("refuses an unknown token request instead of handing off the native coin", () => {
    const merchant = "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045";
    expect(detectExternalCrypto(`ethereum:0x1111111111111111111111111111111111111111@1/transfer?address=${merchant}&uint256=1`)).toBeNull();
    expect(detectExternalCrypto(`ethereum:0xdAC17F958D2ee523a2206206994597C13D831ec7@137/transfer?address=${merchant}`)).toBeNull();
    expect(detectExternalCrypto(`ethereum:0xdAC17F958D2ee523a2206206994597C13D831ec7@1/approve?address=${merchant}`)).toBeNull();
    expect(
      detectExternalCrypto("solana:7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU?amount=1&spl-token=So11111111111111111111111111111111111111112"),
    ).toBeNull();
    expect(detectExternalCrypto("solana:7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU?spl-token=toString")).toBeNull();
  });

  it("detects Solana, Litecoin, Dogecoin, BCH, ZEC, XRP, ADA, TRON, TON, SUI, THOR, MAYA, NEAR", () => {
    expect(detectExternalCrypto("7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU")).toMatchObject({ chain: "SOL", assetId: "SOL.SOL" });
    expect(detectExternalCrypto("solana:7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU?amount=2.5")).toMatchObject({ chain: "SOL", externalAmount: "2.5" });
    expect(detectExternalCrypto("ltc1q2w3e4r5t6y7u8i9o0p1a2s3d4f5g6h7j8k9l0m")).toMatchObject({ chain: "LTC", assetId: "LTC.LTC" });
    expect(detectExternalCrypto("DH5yaieqoZN36fDVciNyRueRGvGLR3mr7L")).toMatchObject({ chain: "DOGE", assetId: "DOGE.DOGE" });
    expect(detectExternalCrypto("bitcoincash:qpm2qsznhks23z7629mms6s4cwef74vcwvy22gdx6a")).toMatchObject({ chain: "BCH", assetId: "BCH.BCH" });
    expect(detectExternalCrypto("t1Rv4exT7bqhZqi2j7xz8bUHDMxwosrjADU")).toMatchObject({ chain: "ZEC", assetId: "ZEC.ZEC" });
    expect(detectExternalCrypto("rEb8TK3gBgk5auZkwc6sHnwrGVJH8DuaLh")).toMatchObject({ chain: "XRP", assetId: "XRP.XRP" });
    expect(detectExternalCrypto("addr1qxy2kgdygjrsqtzq2n0yrf2493p83kkfjhx0wlh2kgdygjrsqtzq2n0yrf2493p83kkfjhx0wlh")).toMatchObject({ chain: "ADA", assetId: "ADA.ADA" });
    expect(detectExternalCrypto("TNPeeaaFB7K9cmo4uQpcU32zGK8G1NYqeL")).toMatchObject({ chain: "TRON", assetId: "TRON.TRX" });
    expect(detectExternalCrypto("EQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAM9c")).toMatchObject({ chain: "TON", assetId: "TON.GRAM" });
    expect(
      detectExternalCrypto("ton://transfer/EQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAM9c?amount=1500000000"),
    ).toMatchObject({ chain: "TON", assetId: "TON.GRAM", externalAmount: "1.5" });
    expect(
      detectExternalCrypto("ton://transfer/EQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAM9c?amount=1500000000&text=exchange-memo"),
    ).toBeNull();
    const suiAddr = "0x" + "ab".repeat(32);
    expect(detectExternalCrypto(suiAddr)).toMatchObject({ chain: "SUI", assetId: "SUI.SUI" });
    const suiUri = buildDepositUri({ id: "SUI.SUI", chain: "SUI", decimals: 9 }, suiAddr, "1.2");
    expect(detectExternalCrypto(suiUri)).toMatchObject({ chain: "SUI", assetId: "SUI.SUI", address: suiAddr, externalAmount: "1.2" });
    expect(detectExternalCrypto("thor1q2w3e4r5t6y7u8i9o0p1a2s3d4f5g6h7j8k9l0")).toMatchObject({ chain: "THOR", assetId: "THOR.RUNE" });
    expect(detectExternalCrypto("maya1q2w3e4r5t6y7u8i9o0p1a2s3d4f5g6h7j8k9l0")).toMatchObject({ chain: "MAYA", assetId: "MAYA.CACAO" });
    expect(detectExternalCrypto("alice.near")).toMatchObject({ chain: "NEAR", assetId: "NEAR.NEAR" });
  });
});

const XRP = "rN7n7otQDd6FczFgLdSqtcsAUxDkw6fzRH";
const SOL = "7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU";
const TON = "EQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAM9c";
const XLM = "GA7QYNF7SOWQ3GLR2BGMZEHXAVIRZA4KVWLTJJFC7MGXUA74P7UJVSGZ";

describe("a tag or memo a swap cannot send", () => {
  it.each([
    ["an XRP destination tag", `ripple:${XRP}?amount=100&dt=104398712`],
    ["an xrp-scheme destination tag", `xrp:${XRP}?amount=5&dt=77`],
    ["an XRP tag of 0", `ripple:${XRP}?dt=0`],
    ["an XRP tag in capitals", `XRPL:${XRP}?DT=104398712`],
    ["an XRP tag after the bare address", `${XRP}?dt=104398712`],
    ["an XRP memo", `xrpl:${XRP}?memo=order-7`],
    ["an XRP X-address", "X7AcgcsBL6XDcUb289X4mJ8djcdyKaGZMhc9YTE92ehJ2Fu"],
    ["a Solana Pay memo", `solana:${SOL}?amount=1&memo=order-7`],
    ["a Solana Pay reference", `solana:${SOL}?amount=1&reference=82ZJ7nbGpixjeDCmEhUcmwXYfvurzAgGdtSMuHnUgyny`],
    ["a TON comment", `ton://transfer/${TON}?amount=1500000000&text=104398712`],
    ["a TON payload", `ton://transfer/${TON}?bin=te6cckEBAQEAAgAAAEysuc0`],
    ["a Stellar memo", `web+stellar:pay?destination=${XLM}&amount=5&memo=104398712`],
    ["a Stellar memo after the bare address", `${XLM}?memo=104398712`],
    ["a memo ID", `xrpl:${XRP}?memo_id=7`],
    ["a tag spelled with a dash", `ripple:${XRP}?destination-tag=5`],
    ["a tag in a link copied with &amp;", `ripple:${XRP}?amount=5&amp;dt=104398712`],
    ["a tag after a second ?", `ripple:${XRP}?amount=5?dt=104398712`],
    ["a tag after a semicolon", `ripple:${XRP}?amount=5;dt=104398712`],
    ["a tag after a #", `ripple:${XRP}?amount=5#dt=104398712`],
    ["an X-address in a link", "ripple:X7AcgcsBL6XDcUb289X4mJ8djcdyKaGZMhc9YTE92ehJ2Fu?amount=5"],
    ["another chain's nonce", `ton://transfer/${TON}?amount=1&nonce=ab`],
    ["a Sui payment's nonce", `sui:pay?receiver=0x${"ab".repeat(32)}&amount=1000000000&nonce=order-7`],
    ["a numbered Zcash memo", "zcash:t1Rv4exT7bqhZqi2j7xz8bUHDMxwosrjADU?amount=1&memo.1=VGhhbmtz"],
    ["data for the payee", "ethereum:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045?value=1&data=0x1234"],
    ["a Stellar muxed address", "MA7QYNF7SOWQ3GLR2BGMZEHXAVIRZA4KVWLTJJFC7MGXUA74P7UJUAAAAAAAAAAAACJUQ"],
    ["a Bitcoin Cash OP_RETURN", "bitcoincash:qpm2qsznhks23z7629mms6s4cwef74vcwvy22gdx6a?amount=1&op_return_raw=0450415900"],
    ["a Zcash memo", "zcash:t1Rv4exT7bqhZqi2j7xz8bUHDMxwosrjADU?memo=VGhhbmtz"],
  ])("refuses %s and says why", (_, link) => {
    expect(carriesMemo(link)).toBe(true);
    expect(detectExternalCrypto(link)).toBeNull();
    expect(validateDexAddress("XRP", link)).toBe("Swaps can't send a tag or memo. Use an address that needs none.");
  });

  it.each(["", "xrp:", "ripple:", "xrpl:", "XRP:", "RIPPLE:", "XRPL:"].flatMap((scheme) =>
    [":", "%3A", "%253A"].flatMap((colon) => [`${scheme}${XRP}${colon}12345`, `${scheme}${XRP}${colon}12345?amount=5`]),
  ))("blocks a typed or scanned XRP colon tag in %s", (link) => {
    expect(carriesMemo(link)).toBe(true);
    expect(validateDexAddress("XRP", link)).toBe("Swaps can't send a tag or memo. Use an address that needs none.");
    expect(detectExternalCrypto(link)).toBeNull();
    expect(payableAmong([link], link)).toBe(false);
    expect(payableAmong([link, XRP], link)).toBe(false);
    expect(payableAmong([link, XRP], XRP)).toBe(false);
    expect(payableAmong([XRP, link], XRP)).toBe(false);
    const other = "rEb8TK3gBgk5auZkwc6sHnwrGVJH8DuaLh";
    expect(payableAmong([link, other], other)).toBe(true);
  });

  it.each(["xrp", "ripple", "XRPL"])("refuses encoded tags in a %s link", (scheme) => {
    for (const query of ["dt%3D5", "amount=5%26dt%3d77", "dt%3D5&label=%zz"]) {
      const tagged = `${scheme}:${XRP}?${query}`;
      expect(carriesMemo(tagged), tagged).toBe(true);
      expect(detectExternalCrypto(tagged)).toBeNull();
      expect(payableAmong([XRP, tagged], XRP)).toBe(false);
    }
    expect(carriesMemo(`${scheme}:${XRP}?label=%zz`)).toBe(false);
  });

  it.each([
    `${XRP}:12345&amp;amount=5`, `${XRP}:12345#x`, `xrp:${XRP}:12345#x`, `xrp:${XRP}:12345&amp;amount=5`,
    `${XRP}: 12345`, `${XRP} :12345`, `xrp: ${XRP}:12345`, `${XRP} 12345`, `${XRP}%3A12345`, `${XRP}:dt=5`,
  ])("does not fall back to the bare account beside %s", (text) => {
    const other = "rEb8TK3gBgk5auZkwc6sHnwrGVJH8DuaLh";
    for (const codes of [[XRP, text], [text, XRP]]) expect(payableAmong(codes, XRP)).toBe(false);
    for (const codes of [[other, text], [text, other]]) expect(payableAmong(codes, other)).toBe(true);
  });

  it("keeps the payable XRP amount link when scanned beside its bare address", () => {
    const link = `xrp:${XRP}?amount=5`;
    for (const codes of [[XRP, link], [link, XRP]]) {
      expect(payableAmong(codes, link)).toBe(true);
      expect(payableAmong(codes, XRP)).toBe(false);
    }
    expect(payableAmong([XRP, XRP], XRP)).toBe(true);
  });

  it("still reads links with no tag, an empty one, or a note for the payer", () => {
    expect(detectExternalCrypto(`ripple:${XRP}?amount=100`)).toMatchObject({ chain: "XRP", address: XRP, externalAmount: "100" });
    expect(detectExternalCrypto(`ripple:${XRP}?amount=100&dt=`)).toMatchObject({ chain: "XRP", externalAmount: "100" });
    expect(detectExternalCrypto(`xrp:${XRP}?amount=5`)).toMatchObject({ chain: "XRP", address: XRP, externalAmount: "5" });
    expect(detectExternalCrypto(`solana:${SOL}?amount=1&label=Shop&message=Thanks`)).toMatchObject({ chain: "SOL", externalAmount: "1" });
    expect(detectExternalCrypto(`ton://transfer/${TON}?amount=1500000000`)).toMatchObject({ chain: "TON", externalAmount: "1.5" });
    expect(detectExternalCrypto("ethereum:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045@1?value=500000000000000000&nonce=5&data=0x")).toMatchObject({ chain: "ETH", externalAmount: "0.5" });
    expect(detectExternalCrypto("bitcoin:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4?amount=0.1&memo=Lunch")).toMatchObject({ chain: "BTC", externalAmount: "0.1" });
  });

  it("takes a Stellar address alone as a swap's destination", () => {
    expect(validateDexAddress("STELLAR", XLM)).toBeNull();
    for (const text of [`${XLM}:104398712`, `web+stellar:pay?destination=${XLM}&amount=5`, `stellar:${XLM}`]) {
      expect(validateDexAddress("STELLAR", text), text).toBe("Enter a valid Stellar address (G…).");
    }
  });

  it("refuses a Stellar address with a letter changed, and a Starknet one cut short", () => {
    expect(validateDexAddress("STELLAR", XLM.replace("GMZ", "GMB"))).toBe("This Stellar address has a typo. Check it and try again.");
    expect(validateDexAddress("STELLAR", "CCW67TSZV3SSS2HXMBQ5JFGCKJNXKZM7UQUWUZPUTHXSTZLEO7SJMI75")).toBeNull();
    const strk = "0x049d36570d4e46f48e99674bd3fcc84644ddd6b96f7c741b1562b82f9e004dc7";
    expect(validateDexAddress("STRK", strk)).toBeNull();
    expect(validateDexAddress("STRK", strk.replace("0x0", "0x"))).toBeNull();
    expect(validateDexAddress("STRK", strk.slice(0, 20))).toBe("Enter a valid Starknet address (0x + 64 hex chars).");
  });

  it("leaves Dash links and other text alone", () => {
    expect(carriesMemo("dash:tdash1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq9f8e7d?memo=hi")).toBe(false);
    expect(carriesMemo("Xj1x4W7mX7a9f3vG2h5k8n2p4q6r8s1t2u")).toBe(false);
    expect(carriesMemo("https://example.com/?memo=1")).toBe(false);
    expect(carriesMemo("alice")).toBe(false);
    expect(linkRefusal("https://shop.example/transfer")).toBeNull();
  });

  it("knows the chains whose exchanges need one", () => {
    expect(["XRP", "STELLAR", "TON", "THOR", "MAYA"].every(chainUsesMemo)).toBe(true);
    expect(["BTC", "ETH", "SOL", "SUI", "ADA", "TRON", "NEAR", "ZEC"].some(chainUsesMemo)).toBe(false);
  });
});

const USDT_TON = "EQCxE6mUtQJKFnGfaROTKOt1lZbDiiX1kCixRv7Nw2Id_sDs";
const USDC_SUI = "0xdba34672e30cb065b1f93e3ab55318768fd6fef66c15942c9f7cb846e2f900e7::usdc::USDC";
const USDT_TRON = "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t";
const TRON = "TNPeeaaFB7K9cmo4uQpcU32zGK8G1NYqeL";
const SUI = "0x" + "ab".repeat(32);

describe("a link that asks for a token", () => {
  it.each([
    ["USDT on TON", `ton://transfer/${TON}?jetton=${USDT_TON}&amount=2500000`],
    ["its non-bounceable form", `ton://transfer/${TON}?jetton=UQCxE6mUtQJKFnGfaROTKOt1lZbDiiX1kCixRv7Nw2Id_p0p&amount=2500000`],
    ["its raw form", `ton://transfer/${TON}?jetton=0:b113a994b5024a16719f69139328eb759596c38a25f59028b146fecdc3621dfe&amount=2500000`],
  ])("reads %s as that token, in its own decimals", (_, link) => {
    expect(detectExternalCrypto(link)).toMatchObject({ chain: "TON", symbol: "USDT", assetId: `TON.USDT-${USDT_TON}`, address: TON, externalAmount: "2.5" });
    expect(linkRefusal(link)).toBeNull();
  });

  it("reads USDC on Sui and USDT on TRON, whose link has no rule for the amount", () => {
    for (const type of [USDC_SUI, encodeURIComponent(USDC_SUI)]) {
      expect(detectExternalCrypto(`sui:pay?receiver=${SUI}&amount=2500000&coinType=${type}`)).toMatchObject({ symbol: "USDC", assetId: `SUI.USDC-${USDC_SUI}`, address: SUI, externalAmount: "2.5" });
    }
    expect(detectExternalCrypto(`tron:${TRON}?amount=2500000&token=${USDT_TRON}`)).toMatchObject({ symbol: "USDT", assetId: `TRON.USDT-${USDT_TRON}`, address: TRON, externalAmount: null });
  });

  it("reads a link that names the chain's own coin as that coin", () => {
    const full = `0x${"2".padStart(64, "0")}::sui::SUI`;
    for (const type of ["0x2::sui::SUI", full]) expect(detectExternalCrypto(`sui:pay?receiver=${SUI}&amount=1500000000&coinType=${type}`)).toMatchObject({ assetId: "SUI.SUI", externalAmount: "1.5" });
    expect(detectExternalCrypto(`ripple:${XRP}?amount=5&currency=XRP`)).toMatchObject({ assetId: "XRP.XRP", externalAmount: "5" });
    expect(detectExternalCrypto("ethereum:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045@100?symbol=xDAI")).toMatchObject({ assetId: "GNO.XDAI" });
    expect(detectExternalCrypto(`ethereum:0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48@1/transfer?address=0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045&uint256=5000000&token=0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48`)).toMatchObject({ symbol: "USDC", externalAmount: "5" });
    expect(detectExternalCrypto("bitcoin:bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4?amount=0.01&currency=USD&coin=bitcoin")).toMatchObject({ assetId: "BTC.BTC", externalAmount: "0.01" });
    expect(detectExternalCrypto("bitcoincash:qpm2qsznhks23z7629mms6s4cwef74vcwvy22gdx6a?amount=1&currency=USD")).toMatchObject({ assetId: "BCH.BCH", externalAmount: "1" });
    for (const name of ["TON", "GRAM"]) expect(detectExternalCrypto(`ton://transfer/${TON}?amount=1500000000&token=${name}`)).toMatchObject({ assetId: "TON.GRAM", externalAmount: "1.5" });
    expect(detectExternalCrypto(`tron:${TRON}?amount=5&token=trx`)).toMatchObject({ assetId: "TRON.TRX", externalAmount: "5" });
  });

  it.each([
    ["another jetton", `ton://transfer/${TON}?jetton=${TON}&amount=1000000`],
    ["a TON NFT", `ton://transfer/${TON}?nft=${TON}&amount=50000000`],
    ["another Sui coin", `sui:pay?receiver=${SUI}&amount=1000000&coinType=0x5d4b302506645c37ff133b98c4b50a5ae14841659738d6d733d59d0d217a93bf::coin::COIN`],
    ["an XRP multi-purpose token", `ripple:${XRP}?mpt_issuance_id=00002403C84A0A28E0190E208E982C352BBD5006600555CF&amount=100`],
    ["a jetton under another name", `ton://transfer/${TON}?jetton-master=${TON}&amount=1000000`],
    ["a TRC-20 token by its standard", `tron:${TRON}?trc20=TEkxiTehnzSmSe2XqrBj4w32RUN966rdz8&amount=1`],
    ["an ERC-20 payment that leaves out the transfer", "ethereum:0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48@1?address=0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045&uint256=5000000"],
    ["a TRC-20 token named as a currency", `tron:${TRON}?amount=100&currency=USDT`],
    ["an ERC-20 token named as a currency", "ethereum:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045?amount=100&currency=USDC"],
    ["an ERC-20 token by its standard", "ethereum:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045?amount=100&erc20=0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48"],
    ["a TRC-20 transfer", `tron:${USDT_TRON}/transfer?address=${TRON}&uint256=1`],
    ["a TRC-20 payment that leaves out the transfer", `tron:${USDT_TRON}?address=${TRON}&uint256=1`],
    ["another TRC-20 token", `tron:${TRON}?token=TEkxiTehnzSmSe2XqrBj4w32RUN966rdz8&amount=1`],
    ["a TRC-20 token known only by name", `tron:${TRON}?symbol=USDT&amount=1`],
    ["USDT's contract under another name", `tron:${TRON}?symbol=USDD&contract=${USDT_TRON}`],
    ["an XRP issued token", `ripple:${XRP}?amount=100&currency=USD&issuer=rvYAfWj5gh67oV6fW32ZzP3Aw4Eubs59B`],
    ["an XRP issued token inside the amount", `ripple:${XRP}?amount=100/USD/rvYAfWj5gh67oV6fW32ZzP3Aw4Eubs59B`],
    ["a NEAR token", "near:alice.near?token=usdt.tether-token.near&amount=1"],
    ["a Bitcoin Cash token", `bitcoincash:qpm2qsznhks23z7629mms6s4cwef74vcwvy22gdx6a?c=${"ab".repeat(32)}`],
    ["a Cardano token", "web+cardano:addr1qxy2kgdygjrsqtzq2n0yrf2493p83kkfjhx0wlh2kgdygjrsqtzq2n0yrf2493p83kkfjhx0wlh?asset=djed"],
    ["an ERC-20 token beside a plain address", `ethereum:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045?token=0xdAC17F958D2ee523a2206206994597C13D831ec7`],
    ["another ERC-20 token", "ethereum:0x1111111111111111111111111111111111111111@1/transfer?address=0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045&uint256=1"],
    ["another Solana token", `solana:${SOL}?spl-token=So11111111111111111111111111111111111111112`],
  ])("refuses %s, and never as the chain's own coin", (_, link) => {
    expect(detectExternalCrypto(link)).toBeNull();
    expect(linkRefusal(link)).toBe("Swaps can't send the token this link asks for.");
  });

  it("reads Solana's token however its name is spelled", () => {
    for (const key of ["?spl-token", "?splToken", "?SPL-Token", "?label=Shop;spl-token"]) {
      expect(detectExternalCrypto(`solana:${SOL}${key}=EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v&amount=5`), key).toMatchObject({ symbol: "USDC" });
    }
  });

  it("refuses a Solana link that names two different mints, in either order", () => {
    const usdc = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v";
    const usdt = "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB";
    for (const [a, b] of [[usdc, "So11111111111111111111111111111111111111112"], [usdc, usdt], [usdc, ""]]) {
      for (const query of [`splToken=${a}&spl-token=${b}`, `splToken=${b}&spl-token=${a}`, `spl-token=${a}&spl-token=${b}`]) {
        expect(detectExternalCrypto(`solana:${SOL}?${query}&amount=5`), query).toBeNull();
        expect(linkRefusal(`solana:${SOL}?${query}`), query).toBe("Swaps can't send the token this link asks for.");
      }
    }
    expect(detectExternalCrypto(`solana:${SOL}?splToken=${usdc}&spl-token=${usdc}&amount=5`)).toMatchObject({ symbol: "USDC", externalAmount: "5" });
    expect(linkRefusal(`ton://transfer/${TON}?jetton=${USDT_TON}&jetton=${TON}`)).toBe("Swaps can't send the token this link asks for.");
  });

  it("fills in no amount when a link gives two different ones", () => {
    const eth = "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045";
    const transfer = `ethereum:0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48@1/transfer?address=${eth}`;
    for (const link of [
      `ripple:${XRP}?amount=1&amount=5`, `ripple:${XRP}?amount=1;amount=5`, `solana:${SOL}?amount=5&amount=1`,
      `ton://transfer/${TON}?amount=1000000000&amount=2000000000`, `ton://transfer/${TON}?jetton=${USDT_TON}&amount=1&amount=2`,
      `ethereum:${eth}?value=1&value=2`, `ethereum:${eth}?amount=1&value=500000000000000000`, `${transfer}&uint256=1000000&uint256=2000000`, `${transfer}&amount=1&uint256=2000000`,
      `ethereum:${eth}?amount=1&value=1000000000000000000&value=2`, `${transfer}&amount=1&uint256=1000000&uint256=2`,
    ]) expect(detectExternalCrypto(link), link).toMatchObject({ externalAmount: null });
    expect(detectExternalCrypto(`ripple:${XRP}?amount=5&amount=5`)).toMatchObject({ externalAmount: "5" });
    expect(detectExternalCrypto(`ethereum:${eth}?amount=0.50&value=500000000000000000`)).toMatchObject({ externalAmount: "0.5" });
  });

  it("refuses a link that gives two different recipients", () => {
    const [a, b] = ["0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045", "0x60F5fbf16B71914B674fD28e68E3425b4C7Fb6FA"];
    expect(detectExternalCrypto(`ethereum:0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48@1/transfer?address=${a}&address=${b}`)).toBeNull();
    expect(detectExternalCrypto(`ethereum:0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48@1/transfer?address=${a}&address=${a.toLowerCase()}`)).toMatchObject({ symbol: "USDC", address: a });
    expect(detectExternalCrypto(`sui:pay?receiver=${SUI}&receiver=0x${"cd".repeat(32)}`)).toBeNull();
    expect(detectExternalCrypto(`sui:${SUI}?receiver=0x${"cd".repeat(32)}`)).toBeNull();
    expect(detectExternalCrypto(`sui:${SUI}?receiver=${SUI}`)).toMatchObject({ address: SUI });
  });

  it("leaves codes for other addresses alone, and blocks only what a refused code names", () => {
    const eth = "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045";
    const other = "0x60F5fbf16B71914B674fD28e68E3425b4C7Fb6FA";
    const classic = "r9cZA1mLK5R5Am25ArfXFmqgNwjZgnfk59";
    const tagged = "X7AcgcsBL6XDcUb289X4mJ8djcdyKaGZMhc9YTE92ehJ2Fu";
    const badToken = (to: string) => `ethereum:0x1111111111111111111111111111111111111111@1/transfer?address=${to}&uint256=1`;
    const both = (code: string, beside: string) => [payableAmong([code, beside], code), payableAmong([beside, code], code)];
    // A link, or a refused code, for someone else.
    for (const [code, beside] of [
      [other, `ethereum:${eth}?value=500000000000000000`], [other, badToken(eth)], [XRP, tagged], [XRP, `ripple:${classic}?dt=1`],
      [eth, `ton://transfer/${TON}?text=order-7`], [`ethereum:${other}?value=1`, badToken(eth)], [SUI, `sui:pay?receiver=0x${"cd".repeat(32)}&amount=1&coinType=0x5::a::A`],
    ]) expect(both(code, beside), `${code} beside ${beside}`).toEqual([true, true]);
    expect(both(eth, `https://etherscan.example/address/${eth}`)).toEqual([true, true]);
    // Who a refused code pays can't be told, or has a form of its own: it may be this address.
    const bch = "qpm2qsznhks23z7629mms6s4cwef74vcwvy22gdx6a";
    const ada = "addr1qxy2kgdygjrsqtzq2n0yrf2493p83kkfjhx0wlh2kgdygjrsqtzq2n0yrf2493p83kkfjhx0wlh";
    for (const [code, beside] of [
      [classic, `ripple:${classic}%20?dt=1`], [classic, `ripple:pay?account=${classic}&dt=1`], [classic, "ripple:pay?id=7&dt=1"], [ada, `web+cardano://pay/v1/${ada}?memo=5`],
      [USDT_TON, `ton://transfer/${USDT_TON.replace("_", "/")}?text=7`], [USDT_TON, `ton://transfer/${USDT_TON.replace("_", "%5F")}?text=7`],
      ["alice.near", "NEAR:ALICE.NEAR?memo=1"], ["t1Rv4exT7bqhZqi2j7xz8bUHDMxwosrjADU", "zcash:?address.1=t1Rv4exT7bqhZqi2j7xz8bUHDMxwosrjADU&memo.1=a"],
      ["t1Rv4exT7bqhZqi2j7xz8bUHDMxwosrjADU", `zcash:u1${"q".repeat(140)}?memo=a`],
      [eth, `ethereum:shop.eth?data=0xaa&ref=${other}`], [eth, `ethereum:0x1111111111111111111111111111111111111111/transfer?address=shop.eth&from=${other}`],
      [`0x${"0".repeat(4)}${"ab".repeat(30)}`, `sui:pay?receiver=0x${"ab".repeat(30)}&amount=1&coinType=0x5::a::A`],
      [eth, "ethereum:shop.eth?data=0xaa"], [SOL, "solana:https://shop.example/pay?reference=a"], [SUI, `sui:pay?receiver=${SUI}&receiver=0x${"cd".repeat(32)}`],
      [TRON, `tron:${USDT_TRON}/transfer?_to=${TRON}`], [TRON, `tron:${USDT_TRON}/transfer?payee=me`], ["1BpEi6DfDAUFd7GtittLSdBeYJvcoaVggu", `bitcoincash:${bch}?c=${"ab".repeat(32)}`],
    ]) expect(both(code, beside), `${code} beside ${beside}`).toEqual([false, false]);
    // The same address, however it is written.
    for (const [code, beside] of [
      [eth.toLowerCase(), badToken(eth)], [classic, tagged], [`ripple:${classic}?amount=5`, `ripple:${classic}?dt=1`], [TON.replace("EQ", "UQ"), `ton://transfer/${TON}?text=order-7`],
      [`0x${"AB".repeat(32)}`, `sui:pay?receiver=${SUI}&amount=1&coinType=0x5::a::A`], [eth, `ethereum:${eth}@42161`], [`ethereum:${eth}?label=Shop`, `ethereum:${eth}?value=500000000000000000`],
    ]) expect(both(code, beside), `${code} beside ${beside}`).toEqual([false, false]);
  });

  it("waits for the link when an address alone is read beside it, however that address is written", () => {
    const eth = "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045";
    const usdc = `ethereum:0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48@1/transfer?address=${eth}&uint256=5000000`;
    const usdt = `ton://transfer/${TON}?jetton=${USDT_TON}&amount=2500000`;
    for (const [alone, link] of [[eth.toLowerCase(), usdc], [`ethereum:${eth}`, usdc], [`ton:${TON}`, usdt], [TON.replace("EQ", "UQ"), usdt]]) {
      expect(payableAmong([alone, link], alone), alone).toBe(false);
      expect(payableAmong([alone, link], link), link).toBe(true);
    }
    expect(payableAmong([eth, `ethereum:0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48@1?address=${eth}`], eth)).toBe(false);
    expect(payableAmong([eth], eth)).toBe(true);
  });

  it("never comes out of our own deposit codes as another coin", () => {
    const usdc = { id: `SUI.USDC-${USDC_SUI}`, chain: "SUI", decimals: 6 };
    expect(detectExternalCrypto(buildDepositUri(usdc, SUI, "2.5"))).toMatchObject({ assetId: usdc.id, externalAmount: "2.5" });
    expect(detectExternalCrypto(buildDepositUri({ id: "SUI.SUI", chain: "SUI", decimals: 9 }, SUI, "2.5"))).toMatchObject({ assetId: "SUI.SUI", externalAmount: "2.5" });
  });
});

describe("validateDexAddress", () => {
  it("takes a whole 0x address on every Ethereum-type chain Swap can pay, and not a cut-off one", () => {
    const evm = "0x51a1449b3B6D635EddeC781cD47a99221712De97";
    for (const chain of ["ETH", "BERA", "MONAD", "XLAYER", "SCROLL", "PLASMA", "HOOD", "ADI"]) {
      expect(validateDexAddress(chain, evm), chain).toBeNull();
      expect(validateDexAddress(chain, evm.slice(0, -1)), chain).toBe("Enter a valid 0x EVM address (42 characters).");
    }
  });

  it("accepts valid addresses and rejects Dash addresses", () => {
    expect(validateDexAddress("BTC", "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4")).toBeNull();
    expect(validateDexAddress("ARB", "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045")).toBeNull();
    expect(validateDexAddress("BTC", "Xj1x4W7mX7a9f3vG2h5k8n2p4q6r8s1t2u")).not.toBeNull();
    expect(validateDexAddress("THOR", "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4")).not.toBeNull();
  });

  it("accepts Bech32 and Bech32m addresses whose checksum matches", () => {
    for (const [chain, addr] of [
      ["BTC", "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4"],
      ["BTC", "BC1QW508D6QEJXTDG4Y5R3ZARVARY0C5XW7KV8F3T4"],
      ["BTC", "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq"],
      ["BTC", "bc1qrp33g0q5c5txsp9arysrx4k6zdkfs4nce4xj0gdcccefvpysxf3qccfmv3"],
      ["BTC", "bc1p0xlxvlhemja6c4dqv22uapctqupfhlxm9h8z3k2e72q4k9hcz7vqzk5jj0"],
      ["BTC", "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa"],
      ["LTC", "ltc1qd5wm03t5kcdupjuyq5jffpuacnaqahvfsdu8smf8z0u0pqdqpatqsdrn8h"],
      ["LTC", "LM2WMpR1Rp6j3Sa59cMXMs1SPzj9eXpGc1"],
      ["THOR", "thor166n4w5039meulfa3p6ydg60ve6ueac7tlt0jws"],
      ["MAYA", "maya166n4w5039meulfa3p6ydg60ve6ueac7tlu37cq"],
    ]) {
      expect(validateDexAddress(chain, addr), `${chain} ${addr}`).toBeNull();
    }
  });

  it("rejects a Bech32 address with one mistyped character as a typo", () => {
    for (const [chain, name, addr] of [
      ["BTC", "Bitcoin", "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdx"],
      ["BTC", "Bitcoin", "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t5"],
      ["BTC", "Bitcoin", "bc1p0xlxvlhemja6c4dqv22uapctqupfhlxm9h8z3k2e72q4k9hcz7vqzk5jj2"],
      ["BTC", "Bitcoin", "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kemeawh"],
      ["BTC", "Bitcoin", "bc1p0xlxvlhemja6c4dqv22uapctqupfhlxm9h8z3k2e72q4k9hcz7vqh2y7hd"],
      ["LTC", "Litecoin", "ltc1qd5wm03t5kcdupjuyq5jffpuacnaqahvfsdu8smf8z0u0pqdqpatqsdrn8g"],
      ["THOR", "THORChain", "thor166n4w5039meulfa3p6ydg60ve6ueac7tlt0jwq"],
      ["MAYA", "Maya", "maya1x9jj85ugrpf8j0nhq9p7c4qjn9a2ufnhmlvt5e"],
    ]) {
      expect(validateDexAddress(chain, addr), `${chain} ${addr}`).toBe(`This ${name} address has a typo. Check it and try again.`);
    }
  });
});
