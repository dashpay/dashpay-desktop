// Multi-chain external cryptocurrency address and payment URI detector.
// Used on the Pay screen to recognize non-Dash addresses/URIs and hand them off
// to Dash DEX with destination asset, address, and amount pre-filled, as well as
// on the DEX screen for client-side destination/refund address validation.

import { t } from "../i18n";

export interface ExternalCryptoOption {
  assetId: string;
  symbol: string;
  chain: string;
  chainName: string;
  label: string;
}

export interface ExternalCryptoMatch {
  /** Canonical DEX chain code, e.g. "BTC", "ETH", "ARB", "SOL", "LTC". */
  chain: string;
  /** Human-readable network name, e.g. "Bitcoin", "Ethereum". */
  chainName: string;
  /** Primary ticker symbol, e.g. "BTC", "ETH", "SOL". */
  symbol: string;
  /** Default DEX catalog assetId, e.g. "BTC.BTC", "ETH.ETH", "SOL.SOL". */
  assetId: string;
  /** Cleaned destination address without URI scheme or query parameters. */
  address: string;
  /** Optional external-asset amount extracted from a payment URI (e.g. `?amount=0.01`). */
  externalAmount: string | null;
  /** True for 0x EVM addresses where the user may pick Ethereum / Arbitrum / Base / USDC / etc. */
  isEvm: boolean;
  /** Quick network/token choices when `isEvm` is true (bare 0x address). */
  evmChoices: ExternalCryptoOption[];
}

export const EVM_CHOICES: ExternalCryptoOption[] = [
  { assetId: "ETH.ETH", symbol: "ETH", chain: "ETH", chainName: "Ethereum", label: "ETH (Ethereum)" },
  { assetId: "ETH.USDC-0XA0B86991C6218B36C1D19D4A2E9EB0CE3606EB48", symbol: "USDC", chain: "ETH", chainName: "Ethereum", label: "USDC (Ethereum)" },
  { assetId: "ETH.USDT-0XDAC17F958D2EE523A2206206994597C13D831EC7", symbol: "USDT", chain: "ETH", chainName: "Ethereum", label: "USDT (Ethereum)" },
  { assetId: "ARB.ETH", symbol: "ETH", chain: "ARB", chainName: "Arbitrum", label: "ETH (Arbitrum)" },
  { assetId: "ARB.USDC-0XAF88D065E77C8CC2239327C5EDB3A432268E5831", symbol: "USDC", chain: "ARB", chainName: "Arbitrum", label: "USDC (Arbitrum)" },
  { assetId: "BASE.ETH", symbol: "ETH", chain: "BASE", chainName: "Base", label: "ETH (Base)" },
  { assetId: "BASE.USDC-0X833589FCD6EDB6E08F4C7C32D4F71B54BDA02913", symbol: "USDC", chain: "BASE", chainName: "Base", label: "USDC (Base)" },
  { assetId: "OP.ETH", symbol: "ETH", chain: "OP", chainName: "Optimism", label: "ETH (Optimism)" },
  { assetId: "POL.POL", symbol: "POL", chain: "POL", chainName: "Polygon", label: "POL (Polygon)" },
  { assetId: "BSC.BNB", symbol: "BNB", chain: "BSC", chainName: "BNB Chain", label: "BNB (BNB Chain)" },
  { assetId: "AVAX.AVAX", symbol: "AVAX", chain: "AVAX", chainName: "Avalanche", label: "AVAX (Avalanche)" },
];

const EVM_CHAIN_BY_ID: Record<string, { chain: string; chainName: string; symbol: string; assetId: string }> = {
  "1": { chain: "ETH", chainName: "Ethereum", symbol: "ETH", assetId: "ETH.ETH" },
  "10": { chain: "OP", chainName: "Optimism", symbol: "ETH", assetId: "OP.ETH" },
  "56": { chain: "BSC", chainName: "BNB Chain", symbol: "BNB", assetId: "BSC.BNB" },
  "100": { chain: "GNO", chainName: "Gnosis", symbol: "xDAI", assetId: "GNO.XDAI" },
  "137": { chain: "POL", chainName: "Polygon", symbol: "POL", assetId: "POL.POL" },
  "8453": { chain: "BASE", chainName: "Base", symbol: "ETH", assetId: "BASE.ETH" },
  "42161": { chain: "ARB", chainName: "Arbitrum", symbol: "ETH", assetId: "ARB.ETH" },
  "43114": { chain: "AVAX", chainName: "Avalanche", symbol: "AVAX", assetId: "AVAX.AVAX" },
};

export const SPL_TOKENS: Record<string, { symbol: string; assetId: string }> = {
  EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v: { symbol: "USDC", assetId: "SOL.USDC-EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v" },
  Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB: { symbol: "USDT", assetId: "SOL.USDT-Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB" },
};

type LinkToken = { chain: string; symbol: string; assetId: string; contract: string; decimals: number };
/** Tokens a TON, Sui or TRON link can name by contract, as the catalog lists them. */
export const LINK_TOKENS: readonly LinkToken[] = [
  { chain: "TON", symbol: "USDT", contract: "EQCxE6mUtQJKFnGfaROTKOt1lZbDiiX1kCixRv7Nw2Id_sDs", decimals: 6 },
  { chain: "SUI", symbol: "USDC", contract: "0xdba34672e30cb065b1f93e3ab55318768fd6fef66c15942c9f7cb846e2f900e7::usdc::USDC", decimals: 6 },
  { chain: "TRON", symbol: "USDT", contract: "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t", decimals: 6 },
].map((token) => ({ ...token, assetId: `${token.chain}.${token.symbol}-${token.contract}` }));

/** USDC and USDT on these chains use 6 decimals. */
function evmToken(chain: string, contract: string): ExternalCryptoOption | null {
  const suffix = `-${contract.toUpperCase()}`;
  return EVM_CHOICES.find((c) => c.chain === chain && c.assetId.toUpperCase().endsWith(suffix)) ?? null;
}

/** The network of a 0x address that comes without one. */
const ANY_EVM = "Ethereum / EVM";

const BASE58 = /^[1-9A-HJ-NP-Za-km-z]+$/;
const BECH32_CHARSET = "qpzry9x8gf2tvdw0s3jn54khce6mua7l";
const BECH32_GENERATOR = [0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3];
const BECH32_CONST = 1;
const BECH32M_CONST = 0x2bc830a3;

function bech32Polymod(values: number[]): number {
  let chk = 1;
  for (const v of values) {
    const top = chk >>> 25;
    chk = ((chk & 0x1ffffff) << 5) ^ v;
    for (let i = 0; i < 5; i++) if ((top >>> i) & 1) chk ^= BECH32_GENERATOR[i];
  }
  return chk >>> 0;
}

function bech32Decode(raw: string): { hrp: string; data: number[]; constant: number } | null {
  const s = raw.toLowerCase();
  const sep = s.lastIndexOf("1");
  if (sep < 1 || sep + 7 > s.length) return null;
  const hrp = s.slice(0, sep);
  const data: number[] = [];
  for (const ch of s.slice(sep + 1)) {
    const v = BECH32_CHARSET.indexOf(ch);
    if (v < 0) return null;
    data.push(v);
  }
  const expanded = [...hrp].map((c) => c.charCodeAt(0) >> 5);
  expanded.push(0);
  for (const c of hrp) expanded.push(c.charCodeAt(0) & 31);
  return { hrp, data: data.slice(0, -6), constant: bech32Polymod([...expanded, ...data]) };
}

function segwitChecksumOk(s: string, hrp: string): boolean {
  const d = bech32Decode(s);
  if (!d || d.hrp !== hrp || d.data.length === 0) return false;
  return d.constant === (d.data[0] === 0 ? BECH32_CONST : BECH32M_CONST);
}

function bech32ChecksumOk(s: string, hrp: string): boolean {
  const d = bech32Decode(s);
  return d !== null && d.hrp === hrp && d.constant === BECH32_CONST;
}

const BECH32_CHECKS: Record<string, { name: string; prefix: string; ok: (s: string) => boolean }> = {
  BTC: { name: "Bitcoin", prefix: "bc1", ok: (s) => segwitChecksumOk(s, "bc") },
  LTC: { name: "Litecoin", prefix: "ltc1", ok: (s) => segwitChecksumOk(s, "ltc") },
  THOR: { name: "THORChain", prefix: "thor1", ok: (s) => bech32ChecksumOk(s, "thor") },
  MAYA: { name: "Maya", prefix: "maya1", ok: (s) => bech32ChecksumOk(s, "maya") },
};
const DASH_LIKE_BASE58 = /^[X7y8][1-9A-HJ-NP-Za-km-z]{33}$/;
const DASH_LIKE_BECH32 = /^(?:t?dash1|pts1|ps1)[a-z0-9]+$/i;
const DASH_URI = /^(?:dash:|pay:|dashpay:|dashwallet:)/i;

function isDashLike(text: string): boolean {
  return DASH_URI.test(text) || DASH_LIKE_BASE58.test(text) || DASH_LIKE_BECH32.test(text);
}

/** Names in lower case: a QR code is often all capitals (`BITCOIN:BC1…?AMOUNT=…`), which makes it smaller. */
function parseQuery(raw: string): URLSearchParams {
  const q = raw.indexOf("?");
  const params = new URLSearchParams(q >= 0 ? raw.slice(q + 1).replace(/&amp;/gi, "&") : "");
  return new URLSearchParams([...params].map(([key, value]) => [key.toLowerCase(), value]));
}

function stripQuery(raw: string): string {
  const q = raw.indexOf("?");
  return (q >= 0 ? raw.slice(0, q) : raw).trim();
}

/** A link's scheme, address and parameters, whatever separates them; a bare address has no scheme. */
function splitLink(raw: string): { scheme?: string; address: string; params: [string, string][] } {
  const [, scheme, rest] = /^(?:([a-z][a-z0-9+.-]*):(?:\/\/)?)?(.*)$/is.exec(raw.trim())!;
  const [address, ...params] = rest.split(/[?&;#]/);
  return { scheme: scheme?.toLowerCase(), address, params: [...new URLSearchParams(params.join("&"))].map(([key, value]) => [key, value.trim()]) };
}

/** Chains whose exchanges give customers one shared address and tell them apart by a tag, memo or comment. */
const MEMO_CHAINS = new Set(["XRP", "STELLAR", "TON", "THOR", "MAYA"]);

export function chainUsesMemo(chain: string): boolean {
  return MEMO_CHAINS.has(chain.toUpperCase());
}

/** The links read below, and Stellar's. Not Bitcoin's, Litecoin's or Dogecoin's: a memo there is a note to the
 * payer, and none is ever sent. */
const MEMO_SCHEMES = new Set([
  "ethereum", "solana", "bitcoincash", "zcash", "ripple", "xrpl", "xrp", "web+cardano", "cardano", "tron", "ton", "sui", "near", "stellar", "web+stellar",
]);
/** What tells the payee whose payment it is, by `memoKey`: Solana Pay's `reference` and Sui's `nonce` too. */
const MEMO_PARAMS = new Set(["dt", "tag", "destinationtag", "invoiceid", "memo", "memoid", "text", "comment", "bin", "data", "reference", "nonce", "opreturn", "opreturnraw"]);
/** A parameter's name in one spelling: any case, `memo_id`, Zcash's numbered `memo.1`. */
const memoKey = (key: string) => key.toLowerCase().replace(/\.\d+$|[_-]/g, "");
function taggedXrpAddress(raw: string): string | undefined {
  const address = stripQuery(raw.trim()).replace(/^(?:xrp|ripple|xrpl):(?:\/\/)?/i, "");
  return /^(r[1-9A-HJ-NP-Za-km-z]{24,34})(?::|%(?:25)?3[Aa])\d+$/.exec(address)?.[1];
}
/** An XRP X-address and a Stellar M-address hold the tag inside the address. */
const TAGGED_ADDRESS = /^(?:X[1-9A-HJ-NP-Za-km-z]{46}|M[A-Z2-7]{68})$/;
/** An account, or a contract's address. */
const STELLAR_ADDRESS = /^[GC][A-Z2-7]{55}$/;

/** A Stellar address ends in its own CRC16 (XMODEM, low byte first). */
function stellarChecksumOk(address: string): boolean {
  let bits = 0, held = 0;
  const bytes: number[] = [];
  for (const ch of address) {
    held = ((held << 5) | "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".indexOf(ch)) & 0xfff;
    bits += 5;
    if (bits >= 8) bytes.push((held >> (bits -= 8)) & 0xff);
  }
  let crc = 0;
  for (const byte of bytes.slice(0, 33)) {
    crc ^= byte << 8;
    for (let i = 0; i < 8; i++) crc = ((crc << 1) ^ (crc & 0x8000 ? 0x1021 : 0)) & 0xffff;
  }
  return bytes[33] === (crc & 0xff) && bytes[34] === crc >> 8;
}

/** A link or address with a tag or memo in it. The swap providers take an address alone, so paying
 * it would lose the tag: it is refused, never read as the address without it. */
export function carriesMemo(raw: string): boolean {
  const trimmed = raw.trim();
  if (isDashLike(trimmed)) return false;
  if (taggedXrpAddress(trimmed)) return true;
  const { scheme, address, params } = splitLink(raw);
  if (scheme ? !MEMO_SCHEMES.has(scheme) : !TAGGED_ADDRESS.test(address) && !STELLAR_ADDRESS.test(address) && matchBareAddress(address) === null) return false;
  if (TAGGED_ADDRESS.test(address)) return true;
  // An Ethereum link's nonce only counts the payer's transactions, and `0x` is no data.
  const empty = (key: string, value: string) => value === "" || (scheme === "ethereum" && (key === "nonce" || (key === "data" && value === "0x")));
  const hasMemo = ([key, value]: [string, string]) => MEMO_PARAMS.has(memoKey(key)) && !empty(memoKey(key), value);
  if (params.some(hasMemo)) return true;
  if (!raw.includes("%") || !scheme || !["xrp", "ripple", "xrpl"].includes(scheme)) return false;
  // URLSearchParams has decoded each part, including any escaped delimiters in an XRP tag.
  const query = params.map(([key, value]) => value ? `${key}=${value}` : key).join("&");
  return splitLink(`?${query}`).params.some(hasMemo);
}

/** What names a coin in a link, by `memoKey`. Solana's `spl-token` is read with its link (`splMints`). */
const TOKEN_PARAMS = new Set([
  "jetton", "jettonaddress", "jettonmaster", "trc20", "erc20", "bep20", "token", "tokenid", "tokenaddress", "tokencontract", "tokensymbol", "contract", "contractaddress", "contractid", "mint", "cointype", "coin",
  "asset", "assetid", "assetcode", "assetissuer", "reqasset", "issuer", "symbol", "policyid", "propertyid", "mptissuanceid", "category", "c", "nft",
]);

/** Every different mint a Solana link names, however `spl-token` is spelled. */
const splMints = (params: [string, string][]) => [...new Set(params.filter(([key]) => memoKey(key) === "spltoken").map(([, value]) => value))];

/** A token contract in one spelling: a TON address by its hash, whichever of its forms; Sui's own coin at `0x2`. */
function contractKey(chain: string, contract: string): string {
  if (chain === "SUI") return contract.replace(/^0x0*/i, "0x").toLowerCase();
  if (chain !== "TON") return contract;
  const raw = /^0:([0-9a-f]{64})$/i.exec(contract);
  if (raw) return raw[1].toLowerCase();
  if (!/^[A-Za-z0-9+/_-]{48}$/.test(contract)) return contract;
  const bytes = atob(contract.replace(/-/g, "+").replace(/_/g, "/"));
  return [...bytes.slice(2, 34)].map((ch) => ch.charCodeAt(0).toString(16).padStart(2, "0")).join("");
}

/** `match`, a chain's own coin as a link was read, as the coin that link names: itself, a token above, or
 * `null` for any other. Paying the chain's own coin to a link that asks for a token would send the wrong one. */
function asCoinNamed(match: ExternalCryptoMatch, raw: string): ExternalCryptoMatch | null {
  const { chain } = match;
  const { params } = splitLink(raw);
  const amounts = [...new Set(params.filter(([key]) => key.toLowerCase() === "amount").map(([, value]) => value))];
  // An XRP link can name an issued token inside its amount: `100/USD/r…`.
  if (amounts.some((value) => value.includes("/"))) return null;
  // Two different amounts: neither is filled in, the user enters it.
  const amount = amounts.length === 1 ? amounts[0] : "";
  // Bitcoin's kind of link has no tokens: its `currency` is what a price is shown in.
  const names = (key: string) => TOKEN_PARAMS.has(key) || (key === "currency" && !["BTC", "LTC", "DOGE", "BCH"].includes(chain));
  const named = params.filter(([key, value]) => names(memoKey(key)) && value !== "").map(([, value]) => value);
  const own = [match.symbol, match.chainName, match.assetId.split("-")[1]].map((name) => name?.toUpperCase());
  const isOwn = (name: string) => own.includes(name.toUpperCase()) || (chain === "SUI" && contractKey(chain, name) === "0x2::sui::sui");
  if (named.every(isOwn)) return amounts.length > 1 ? { ...match, externalAmount: null } : match;
  const token = LINK_TOKENS.find((t) => t.chain === chain && named.some((name) => contractKey(chain, name) === contractKey(chain, t.contract)));
  if (!token || !named.every((name) => name.toUpperCase() === token.symbol || contractKey(chain, name) === contractKey(chain, token.contract))) return null;
  // TON and Sui count a token in its smallest unit. TRON has no rule, so its amount is left to the user.
  const units = chain === "TRON" ? null : weiToDecimal(/^\d+$/.test(amount) ? amount : null, token.decimals);
  return { ...match, symbol: token.symbol, assetId: token.assetId, externalAmount: units };
}

/** An Ethereum or TRON link to a token's contract, which names the payee as `transfer`'s argument. */
const isTokenCall = (scheme: string | undefined, address: string, params: [string, string][]) =>
  (scheme === "ethereum" || scheme === "tron") && (/\/transfer$/i.test(address) || params.some(([key]) => key === "uint256" || key === "address"));

/** Why a payment link or address to another chain is refused, or `null`: a tag or memo, or a coin swaps can't send. */
export function linkRefusal(raw: string): string | null {
  if (carriesMemo(raw)) return t("dex.address.noMemo");
  const input = raw.trim();
  if (isDashLike(input)) return null;
  const own = readExternal(input);
  const { scheme, address, params } = splitLink(input);
  const asksToken = own ? !asCoinNamed(own, input)
    : (scheme === "solana" && splMints(params).length > 0) || isTokenCall(scheme, address, params);
  return asksToken ? t("dex.address.unknownToken") : null;
}

/** `raw` divided by 10^`decimals`, digit for digit: `null` unless it is a number above zero. Takes an exponent, as
 * EIP-681 allows (`1.5e18`) and as a shop's code writes a small amount (`5e-7`). */
function exactDecimal(raw: string, decimals = 0): string | null {
  const m = /^(\d*)(?:\.(\d+))?(?:e([+-]?)0*(\d{1,2}))?$/i.exec(raw.trim());
  if (!m || m[0].length > 100 || !(m[1] || m[2])) return null;
  const digits = m[1] + (m[2] ?? "");
  const point = m[1].length + Number(`${m[3] ?? ""}${m[4] ?? 0}`) - decimals;
  const whole = (point > 0 ? digits.slice(0, point).padEnd(point, "0") : "").replace(/^0+/, "") || "0";
  const frac = (point >= 0 ? digits.slice(point) : "0".repeat(-point) + digits).replace(/0+$/, "");
  const out = frac ? `${whole}.${frac}` : whole;
  return out === "0" ? null : out;
}

const parsePositiveAmount = (raw: string | null): string | null => (raw ? exactDecimal(raw) : null);

/** An amount given in a coin's smallest unit, which has no fraction of its own. */
function weiToDecimal(raw: string | null, decimals = 18): string | null {
  const out = raw ? exactDecimal(raw, decimals) : null;
  return out !== null && (out.split(".")[1] ?? "").length <= decimals ? out : null;
}

function makeMatch(
  chain: string,
  chainName: string,
  symbol: string,
  assetId: string,
  address: string,
  externalAmount: string | null = null,
  isEvm = false,
): ExternalCryptoMatch {
  return {
    chain,
    chainName,
    symbol,
    assetId,
    address,
    externalAmount,
    isEvm,
    evmChoices: isEvm ? EVM_CHOICES : [],
  };
}

/** An address all in capitals whose letter case says nothing, as a QR code holds it: in its usual small letters. */
const CAPITALS = /^(?:(?:BC1|LTC1|ADDR1|THOR1|MAYA1|U1)[A-Z0-9]+|[QP][A-Z0-9]{41})$/;

function matchBareAddress(raw: string, amount: string | null = null): ExternalCryptoMatch | null {
  const trimmed = raw.trim();
  const s = CAPITALS.test(trimmed) ? trimmed.toLowerCase() : trimmed;
  if (!s || isDashLike(s)) return null;

  // Bitcoin Bech32 / Taproot (bc1q / bc1p)
  if (/^bc1[qpzry9x8gf2tvdw0s3jn54khce6mua7l]{38,87}$/i.test(s)) {
    return makeMatch("BTC", "Bitcoin", "BTC", "BTC.BTC", s, amount);
  }
  // Bitcoin Legacy / P2SH (1... or 3..., 26-35 chars)
  if (/^[13][1-9A-HJ-NP-Za-km-z]{25,34}$/.test(s)) {
    return makeMatch("BTC", "Bitcoin", "BTC", "BTC.BTC", s, amount);
  }
  // Sui 32-byte hex (must be checked before 20-byte EVM)
  if (/^0x[0-9a-fA-F]{64}$/.test(s)) {
    return makeMatch("SUI", "Sui", "SUI", "SUI.SUI", s, amount);
  }
  // EVM 20-byte hex (Ethereum, Arbitrum, Base, Optimism, Polygon, BNB, Avalanche, Gnosis)
  if (/^0x[0-9a-fA-F]{40}$/.test(s)) {
    return makeMatch("ETH", ANY_EVM, "ETH", "ETH.ETH", s, amount, true);
  }
  // Litecoin Bech32 / Legacy / P2SH
  if (/^ltc1[a-z0-9]{38,59}$/i.test(s) || /^[LM][1-9A-HJ-NP-Za-km-z]{26,33}$/.test(s)) {
    return makeMatch("LTC", "Litecoin", "LTC", "LTC.LTC", s, amount);
  }
  // Dogecoin P2PKH (D..., 34 chars)
  if (/^D[1-9A-HJ-NP-Za-km-z]{33}$/.test(s)) {
    return makeMatch("DOGE", "Dogecoin", "DOGE", "DOGE.DOGE", s, amount);
  }
  // Bitcoin Cash CashAddr (q... or p..., 42 chars)
  if (/^[qp][a-z0-9]{41}$/i.test(s)) {
    return makeMatch("BCH", "Bitcoin Cash", "BCH", "BCH.BCH", s, amount);
  }
  // Zcash transparent (t1/t3) or unified (u1)
  if (/^t[13][1-9A-HJ-NP-Za-km-z]{33}$/.test(s) || /^u1[a-z0-9]{100,}$/i.test(s)) {
    return makeMatch("ZEC", "Zcash", "ZEC", "ZEC.ZEC", s, amount);
  }
  // XRP Ledger classic address (r..., 25-35 chars)
  if (/^r[1-9A-HJ-NP-Za-km-z]{24,34}$/.test(s)) {
    return makeMatch("XRP", "XRP Ledger", "XRP", "XRP.XRP", s, amount);
  }
  // Cardano Shelley (addr1...)
  if (/^addr1[a-z0-9]{50,}$/i.test(s)) {
    return makeMatch("ADA", "Cardano", "ADA", "ADA.ADA", s, amount);
  }
  // TRON (T..., 34 chars)
  if (/^T[1-9A-HJ-NP-Za-km-z]{33}$/.test(s)) {
    return makeMatch("TRON", "TRON", "TRX", "TRON.TRX", s, amount);
  }
  // TON user-friendly (EQ... / UQ..., 48 chars base64url). Its coin has been Gram (GRAM) since June 2026.
  if (/^(?:EQ|UQ)[A-Za-z0-9_-]{46}$/.test(s)) {
    return makeMatch("TON", "TON", "GRAM", "TON.GRAM", s, amount);
  }
  // THORChain (thor1...)
  if (/^thor1[a-z0-9]{38}$/i.test(s)) {
    return makeMatch("THOR", "THORChain", "RUNE", "THOR.RUNE", s, amount);
  }
  // Maya Protocol (maya1...)
  if (/^maya1[a-z0-9]{38}$/i.test(s)) {
    return makeMatch("MAYA", "Maya Protocol", "CACAO", "MAYA.CACAO", s, amount);
  }
  // NEAR named account (*.near)
  if (/^[a-z0-9](?:[a-z0-9._-]{0,62}[a-z0-9])?\.near$/.test(s)) {
    return makeMatch("NEAR", "NEAR", "NEAR", "NEAR.NEAR", s, amount);
  }
  // Solana Ed25519 Base58 public key (43-44 chars, never Dash prefix)
  if (s.length >= 43 && s.length <= 44 && BASE58.test(s)) {
    return makeMatch("SOL", "Solana", "SOL", "SOL.SOL", s, amount);
  }
  return null;
}

/**
 * Recognizes an external (non-Dash) cryptocurrency address or payment URI.
 * Returns `null` for Dash addresses, Dash URIs, plain usernames, unrecognized text, or a link it
 * can't pay as asked (`linkRefusal`).
 */
export function detectExternalCrypto(raw: string): ExternalCryptoMatch | null {
  const input = raw.trim();
  if (!input || isDashLike(input) || carriesMemo(input)) return null;
  const match = readExternal(input);
  return match && asCoinNamed(match, input);
}

/** `input` as its chain's address and amount, before the coin a link names is read. */
function readExternal(input: string): ExternalCryptoMatch | null {
  const schemeMatch = /^([a-z][a-z0-9+.-]*):(.*)$/i.exec(input);
  if (schemeMatch) {
    const scheme = schemeMatch[1].toLowerCase();
    const rest = schemeMatch[2];
    const params = parseQuery(rest);
    const body = stripQuery(rest).replace(/^\/\//, "");
    const amount = parsePositiveAmount(params.get("amount"));
    /** The one value of a parameter: none for one given twice with different values. */
    const only = (key: string) => (new Set(params.getAll(key).map((value) => value.trim().toLowerCase())).size === 1 ? params.get(key) : null);
    /** The amount, also given in the smallest unit as `key`, unless any of them differ. */
    const agreed = (key: string, decimals?: number) => {
      const other = weiToDecimal(only(key), decimals);
      if ((params.has(key) && other === null) || (amount !== null && other !== null && amount !== other)) return null;
      return amount ?? other;
    };

    /** TON and Sui count `amount` in the smallest unit, unless it is written with a fraction. */
    const nano = () => (/^\d*\.\d+$/.test(params.get("amount")?.trim() ?? "") ? amount : weiToDecimal(params.get("amount"), 9));

    switch (scheme) {
      case "bitcoin": {
        const m = matchBareAddress(body, amount);
        return m && m.chain === "BTC" ? m : null;
      }
      case "ethereum": {
        // EIP-681: ethereum:[pay-]<addr>[@<chainId>][/transfer?address=...&uint256=...]
        const cleanBody = body.replace(/^pay-/i, "");
        const [addrWithChain, fn] = cleanBody.split("/");
        const [addr, chainId] = addrWithChain.split("@");
        if (fn !== undefined) {
          const evm = EVM_CHAIN_BY_ID[chainId || "1"];
          const token = fn === "transfer" && evm && /^0x[0-9a-fA-F]{40}$/.test(addr) ? evmToken(evm.chain, addr) : null;
          const to = only("address")?.trim() ?? "";
          if (!token || !/^0x[0-9a-fA-F]{40}$/.test(to)) return null;
          return makeMatch(token.chain, evm.chainName, token.symbol, token.assetId, to, agreed("uint256", 6));
        }
        const recipient = addr;
        if (params.has("uint256") || params.has("address")) return null;
        if (!/^0x[0-9a-fA-F]{40}$/.test(recipient)) return null;
        const val = agreed("value");
        if (chainId !== undefined) {
          const evm = EVM_CHAIN_BY_ID[chainId];
          if (!evm) return null;
          return makeMatch(evm.chain, evm.chainName, evm.symbol, evm.assetId, recipient, val, true);
        }
        return makeMatch("ETH", ANY_EVM, "ETH", "ETH.ETH", recipient, val, true);
      }
      case "solana": {
        if (!(body.length >= 32 && body.length <= 44 && BASE58.test(body))) return null;
        const mints = splMints(splitLink(input).params);
        if (mints.length === 0) return makeMatch("SOL", "Solana", "SOL", "SOL.SOL", body, amount);
        const token = mints.length === 1 && Object.hasOwn(SPL_TOKENS, mints[0]) ? SPL_TOKENS[mints[0]] : null;
        return token ? makeMatch("SOL", "Solana", token.symbol, token.assetId, body, amount) : null;
      }
      case "litecoin": {
        const m = matchBareAddress(body, amount);
        return m && m.chain === "LTC" ? m : null;
      }
      case "dogecoin": {
        const m = matchBareAddress(body, amount);
        return m && m.chain === "DOGE" ? m : null;
      }
      case "bitcoincash": {
        const m = matchBareAddress(body, amount);
        if (m && m.chain === "BCH") return { ...m, address: `bitcoincash:${m.address}` };
        if (/^[13][1-9A-HJ-NP-Za-km-z]{25,34}$/.test(body)) {
          return makeMatch("BCH", "Bitcoin Cash", "BCH", "BCH.BCH", body, amount);
        }
        return null;
      }
      case "zcash": {
        const m = matchBareAddress(body, amount);
        return m && m.chain === "ZEC" ? m : null;
      }
      case "ripple":
      case "xrpl":
      case "xrp": {
        const m = matchBareAddress(body, amount);
        return m && m.chain === "XRP" ? m : null;
      }
      case "web+cardano":
      case "cardano": {
        const m = matchBareAddress(body, amount);
        return m && m.chain === "ADA" ? m : null;
      }
      case "tron": {
        if (params.has("uint256") || params.has("address")) return null;
        const m = matchBareAddress(body, amount);
        return m && m.chain === "TRON" ? m : null;
      }
      case "ton": {
        const addr = body.replace(/^transfer\//i, "");
        const m = matchBareAddress(addr, nano());
        return m && m.chain === "TON" ? m : null;
      }
      case "sui": {
        const receivers = [...params.getAll("receiver"), ...(matchBareAddress(body)?.chain === "SUI" ? [body] : [])].map((value) => value.trim()).filter(Boolean);
        const receiver = new Set(receivers.map((value) => value.toLowerCase())).size > 1 ? "" : receivers[0] ?? body;
        const m = matchBareAddress(receiver, nano());
        return m && m.chain === "SUI" ? m : null;
      }
      case "near": {
        const m = matchBareAddress(body, amount);
        return m && m.chain === "NEAR" ? m : null;
      }
      default:
        return null;
    }
  }

  return matchBareAddress(input);
}

const XRP_BASE58 = "rpshnaf39wBUDNEGHJKLM4PQRST7VWXYZ2bcdeCg65jkm8oFqi1tuvAxyz";

/** One spelling for an address that has several: letter case, TON's forms, an XRP X-address and its classic one. */
function addressKey(raw: string): string {
  const address = raw.trim().replace(/^bitcoincash:/i, "");
  if (/^(?:[EUk0]Q[A-Za-z0-9_-]{46}|0:[0-9a-f]{64})$/i.test(address)) return contractKey("TON", address);
  if (/^(?:0x|bc1|ltc1|addr1|thor1|maya1|u1)[a-z0-9]+$/i.test(address) || /^[qp][a-z0-9]{41}$/i.test(address)) return address.toLowerCase();
  if (/^(?:r[1-9A-HJ-NP-Za-km-z]{24,34}|X[1-9A-HJ-NP-Za-km-z]{46})$/.test(address)) {
    const value = [...address].reduce((n, ch) => n * 58n + BigInt(XRP_BASE58.indexOf(ch)), 0n);
    // The account's 20 bytes, after the version: one byte of 25, or two of an X-address's 35.
    return address.startsWith("r") ? value.toString(16).padStart(50, "0").slice(2, 42) : value.toString(16).padStart(70, "0").slice(4, 44);
  }
  return address;
}

function decoded(text: string): string {
  try {
    return decodeURIComponent(text).trim();
  } catch {
    return text.trim();
  }
}

/** Parameters that name who is paid, by `memoKey`. */
const PAYEE_PARAMS = new Set(["address", "receiver", "recipient", "destination", "to", "account", "payee"]);

/** The addresses a refused code names, or `null` when who it pays can't be told: it then stands for any. */
function addressesIn(text: string): string[] | null {
  const tagged = taggedXrpAddress(text);
  if (tagged) return [addressKey(tagged)];
  const { scheme, address, params } = splitLink(text);
  // One Bitcoin Cash or Zcash account has addresses that share no letters.
  if (scheme === "bitcoincash" || scheme === "zcash") return null;
  const read = (part: string): string | null => {
    let plain = decoded(part);
    // TON allows plain base64 too, and Sui an address without its leading zeros.
    if (/^[EUk0]Q[A-Za-z0-9+/_-]{46}$/.test(plain)) plain = plain.replace(/\+/g, "-").replace(/\//g, "_");
    if (scheme === "sui" && /^0x[0-9a-f]{1,63}$/i.test(plain)) plain = `0x${plain.slice(2).padStart(64, "0")}`;
    return TAGGED_ADDRESS.test(plain) || matchBareAddress(plain) !== null ? addressKey(plain) : null;
  };
  const own = address.replace(/^(?:transfer\/|pay-)/i, "");
  const path = [own, ...own.split(/[@/]/)].map(read).filter((key) => key !== null);
  const payees = params.filter(([key]) => PAYEE_PARAMS.has(memoKey(key))).map(([, value]) => read(value));
  if (payees.includes(null)) return null;
  // A token call's own address is the contract: the payee is an argument.
  if (payees.length === 0 && isTokenCall(scheme, address, params)) return null;
  const named = [...path, ...payees.filter((key) => key !== null)];
  return named.length > 0 ? named : null;
}

/** A link that leaves nothing to choose on Send: how much, of which coin, on which network. An EVM link without a
 * chain leaves the network to the user. */
export const asksExactly = (m: ExternalCryptoMatch): boolean => m.externalAmount !== null && m.chainName !== ANY_EVM;

/** A code says which coin or how much, beyond its address. */
const saysMore = (m: ExternalCryptoMatch) => m.externalAmount !== null || m.assetId !== matchBareAddress(m.address.replace(/^bitcoincash:/, ""))?.assetId;

/** Of several codes read at once, one that can be paid as it stands: not when another for the same address is
 * refused (its tag or token would be lost), nor an address alone beside a link that says which coin or how much. */
export function payableAmong(texts: readonly string[], code: string): boolean {
  const match = detectExternalCrypto(code);
  if (!match) return false;
  const key = addressKey(match.address);
  return texts.every((text) => {
    const other = detectExternalCrypto(text);
    if (other) return saysMore(match) || !saysMore(other) || addressKey(other.address) !== key;
    if (match.chain === "XRP" && decoded(text).includes(match.address)) return false;
    if (linkRefusal(text) !== null) return addressesIn(text)?.includes(key) === false;
    // A link that can't be read at all, such as one that gives two recipients.
    return !(MEMO_SCHEMES.has(splitLink(text).scheme ?? "") && addressesIn(text)?.includes(key));
  });
}

/** Validates an address for a specific DEX chain (client-side helper mirroring dw-app). */
export function validateDexAddress(chain: string, raw: string): string | null {
  if (carriesMemo(raw)) return t("dex.address.noMemo");
  const shapeError = validateDexAddressShape(chain, raw);
  if (shapeError) return shapeError;
  const s = raw.trim();
  if (chain.toUpperCase() === "STELLAR" && !stellarChecksumOk(s)) return t("dex.address.typo", { chain: "Stellar" });
  const check = BECH32_CHECKS[chain.toUpperCase()];
  if (check && s.toLowerCase().startsWith(check.prefix) && !check.ok(s)) {
    return t("dex.address.typo", { chain: check.name });
  }
  return null;
}

function validateDexAddressShape(chain: string, raw: string): string | null {
  const s = raw.trim();
  if (!s) return t("dex.address.enter");
  if (isDashLike(s)) return t("dex.address.dash");
  const c = chain.toUpperCase();
  const evm = new Set([
    "ETH", "ARB", "BASE", "OP", "POL", "BSC", "AVAX", "GNO", "BERA", "MONAD", "XLAYER", "SCROLL", "PLASMA", "HOOD", "ADI",
  ]);
  if (evm.has(c)) {
    return /^0x[0-9a-fA-F]{40}$/.test(s) ? null : t("dex.address.evm");
  }
  switch (c) {
    case "BTC":
      return /^bc1[qpzry9x8gf2tvdw0s3jn54khce6mua7l]{38,87}$/i.test(s) || /^[13][1-9A-HJ-NP-Za-km-z]{25,34}$/.test(s)
        ? null
        : t("dex.address.invalidStarts", { chain: "Bitcoin", starts: "bc1…, 1…, 3…" });
    case "SOL":
      return s.length >= 32 && s.length <= 44 && BASE58.test(s) ? null : t("dex.address.invalid", { chain: "Solana" });
    case "LTC":
      return /^ltc1[a-z0-9]{38,59}$/i.test(s) || /^[LM][1-9A-HJ-NP-Za-km-z]{26,33}$/.test(s)
        ? null
        : t("dex.address.invalidStarts", { chain: "Litecoin", starts: "ltc1…, L…, M…" });
    case "DOGE":
      return /^D[1-9A-HJ-NP-Za-km-z]{33}$/.test(s) ? null : t("dex.address.invalidStarts", { chain: "Dogecoin", starts: "D…" });
    case "BCH":
      return /^(?:bitcoincash:)?[qp][a-z0-9]{41}$/i.test(s) || /^[13][1-9A-HJ-NP-Za-km-z]{25,34}$/.test(s)
        ? null
        : t("dex.address.invalid", { chain: "Bitcoin Cash" });
    case "ZEC":
      return /^t[13][1-9A-HJ-NP-Za-km-z]{33}$/.test(s) || /^u1[a-z0-9]{100,}$/i.test(s)
        ? null
        : t("dex.address.invalid", { chain: "Zcash" });
    case "XRP":
      return /^r[1-9A-HJ-NP-Za-km-z]{24,34}$/.test(s) ? null : t("dex.address.invalidStarts", { chain: "XRP", starts: "r…" });
    case "ADA":
      return /^addr1[a-z0-9]{50,}$/i.test(s) ? null : t("dex.address.invalidStarts", { chain: "Cardano", starts: "addr1…" });
    case "TRON":
      return /^T[1-9A-HJ-NP-Za-km-z]{33}$/.test(s) ? null : t("dex.address.invalidStarts", { chain: "TRON", starts: "T…" });
    case "TON":
      return /^(?:EQ|UQ)[A-Za-z0-9_-]{46}$/.test(s) ? null : t("dex.address.invalidStarts", { chain: "TON", starts: "EQ…, UQ…" });
    case "SUI":
      return /^0x[0-9a-fA-F]{64}$/.test(s) ? null : t("dex.address.hex", { chain: "Sui" });
    case "THOR":
      return /^thor1[a-z0-9]{38}$/i.test(s) ? null : t("dex.address.invalidStarts", { chain: "THORChain", starts: "thor1…" });
    case "MAYA":
      return /^maya1[a-z0-9]{38}$/i.test(s) ? null : t("dex.address.invalidStarts", { chain: "Maya", starts: "maya1…" });
    case "STRK":
      // No checksum of its own, so a cut-off one must not pass; only leading zeros may be left out.
      return /^0x[0-9a-fA-F]{60,64}$/.test(s) ? null : t("dex.address.hex", { chain: "Starknet" });
    case "STELLAR":
      return STELLAR_ADDRESS.test(s) ? null : t("dex.address.invalidStarts", { chain: "Stellar", starts: "G…" });
    case "NEAR":
      return /^[a-z0-9](?:[a-z0-9._-]{0,62}[a-z0-9])?\.near$/.test(s) || /^[0-9a-f]{64}$/i.test(s)
        ? null
        : t("dex.address.near");
    default:
      return s.length >= 16 && !/\s/.test(s) ? null : t("dex.address.destination");
  }
}
