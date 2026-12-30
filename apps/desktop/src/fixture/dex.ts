// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
import { SMALL_CHANGE } from "./send";
import type { AppError, DexAddressRole, DexAsset, DexCatalog, DexOrder, DexQuote, DexQuoteRequest } from "../api/generated/types";
import { detectExternalCrypto, EVM_CHOICES, LINK_TOKENS, validateDexAddress } from "../dex/address";
import type { Handlers } from "./handlers";
import type { World } from "./scenarios";

const fail = (message: string, data: AppError["data"] = null): AppError => ({ code: "invalid_argument", message, data });
const refusedAddress = (role: DexAddressRole) =>
  fail("That Bitcoin address has a typo. Check it and try again.", { kind: "dexAddressRefused", role, permanent: true });

const DASH_PRICE_USD = 32.5;
const NEAR_DASH_DEPOSIT = "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T";
const MAYA_DASH_VAULT = "Xj1x4W7mX7a9f3vG2h5k8n2p4q6r8s1t2u";
const NEAR_BUY_MINIMUMS: Record<string, number> = { "BTC.BTC": 0.000083 };
const XRP_ADDRESS = "rEb8TK3gBgk5auZkwc6sHnwrGVJH8DuaLh";
/** Where the fixture wallet takes a Sell swap's refund. */
const SELL_REFUND_ADDRESS = "XpESxaUmonkq8RaLLp46Brx2K39ggQe226";
/** Engine-style refusal used by the swap back-navigation regression tests. */
const REFUSED_ADDRESS = "1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNb";
/** The product's own name for it: a production build is checked for the fixture's words (check-bundle.mjs). */
const XRP_NAME = detectExternalCrypto(XRP_ADDRESS)!.chainName;
const evmChoiceId = (chain: string, symbol: string) =>
  EVM_CHOICES.find((c) => c.chain === chain && c.symbol === symbol)!.assetId;

const FIXTURE_ASSETS: DexAsset[] = [
  {
    id: "BTC.BTC",
    symbol: "BTC",
    name: "Bitcoin",
    chain: "BTC",
    chainName: "Bitcoin",
    decimals: 8,
    priceUsd: 95_000,
    nearAssetId: "nep141:btc.omft.near",
    mayaAssetId: "BTC.BTC",
    supportsBuy: true,
    supportsSell: true,
    halted: false,
    exampleAddress: "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4",
  },
  {
    id: "ETH.ETH",
    symbol: "ETH",
    name: "Ethereum",
    chain: "ETH",
    chainName: "Ethereum",
    decimals: 18,
    priceUsd: 3_200,
    nearAssetId: "nep141:eth.omft.near",
    mayaAssetId: "ETH.ETH",
    supportsBuy: true,
    supportsSell: true,
    halted: false,
    exampleAddress: "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045",
  },
  {
    id: evmChoiceId("ETH", "USDC"),
    symbol: "USDC",
    name: "Fixture USDC on ETH",
    chain: "ETH",
    chainName: "Ethereum",
    decimals: 6,
    priceUsd: 1,
    nearAssetId: "nep141:eth-fixture-usdc.omft.near",
    mayaAssetId: null,
    supportsBuy: true,
    supportsSell: true,
    halted: false,
    exampleAddress: "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045",
  },
  {
    id: evmChoiceId("ARB", "USDC"),
    symbol: "USDC",
    name: "Fixture USDC on ARB",
    chain: "ARB",
    chainName: "Arbitrum",
    decimals: 6,
    priceUsd: 1,
    nearAssetId: "nep141:arb-fixture-usdc.omft.near",
    mayaAssetId: evmChoiceId("ARB", "USDC"),
    supportsBuy: true,
    supportsSell: true,
    halted: false,
    exampleAddress: "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045",
  },
  {
    id: "ETH.LAUSDC-0x000000000000000000000000000000000000f1c1",
    symbol: "LAUSDC",
    name: "Fixture LAUSDC on ETH",
    chain: "ETH",
    chainName: "Ethereum",
    decimals: 6,
    priceUsd: 0.97,
    nearAssetId: "nep141:eth-fixture-lausdc.omft.near",
    mayaAssetId: null,
    supportsBuy: true,
    supportsSell: true,
    halted: false,
    exampleAddress: "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045",
  },
  {
    id: "BASE.USDC-0x000000000000000000000000000000000000f1c2",
    symbol: "USDC",
    name: "Fixture lookalike USDC on BASE",
    chain: "BASE",
    chainName: "Base",
    decimals: 6,
    priceUsd: 1,
    nearAssetId: "nep141:base-fixture-lookalike-usdc.omft.near",
    mayaAssetId: null,
    supportsBuy: true,
    supportsSell: true,
    halted: false,
    exampleAddress: "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045",
  },
  {
    id: "ETH.GTUSDCP-0x000000000000000000000000000000000000f1c3",
    symbol: "GTUSDCP",
    name: "Fixture GTUSDCP on ETH",
    chain: "ETH",
    chainName: "Ethereum",
    decimals: 6,
    priceUsd: 0.000001,
    nearAssetId: "nep141:eth-fixture-gtusdcp.omft.near",
    mayaAssetId: null,
    supportsBuy: true,
    supportsSell: true,
    halted: false,
    exampleAddress: "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045",
  },
  {
    id: "SOL.SOL",
    symbol: "SOL",
    name: "Solana",
    chain: "SOL",
    chainName: "Solana",
    decimals: 9,
    priceUsd: 185,
    nearAssetId: "nep141:sol.omft.near",
    mayaAssetId: null,
    supportsBuy: true,
    supportsSell: true,
    halted: false,
    exampleAddress: "7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU",
  },
  {
    id: "LTC.LTC",
    symbol: "LTC",
    name: "Litecoin",
    chain: "LTC",
    chainName: "Litecoin",
    decimals: 8,
    priceUsd: 110,
    nearAssetId: "nep141:ltc.omft.near",
    mayaAssetId: null,
    supportsBuy: true,
    supportsSell: true,
    halted: false,
    exampleAddress: "ltc1q2w3e4r5t6y7u8i9o0p1a2s3d4f5g6h7j8k9l0m",
  },
  {
    id: "DOGE.DOGE",
    symbol: "DOGE",
    name: "Dogecoin",
    chain: "DOGE",
    chainName: "Dogecoin",
    decimals: 8,
    priceUsd: 0.28,
    nearAssetId: "nep141:doge.omft.near",
    mayaAssetId: null,
    supportsBuy: true,
    supportsSell: true,
    halted: false,
    exampleAddress: "DH5yaieqoZN36fDVciNyRueRGvGLR3mr7L",
  },
  {
    id: "THOR.RUNE",
    symbol: "RUNE",
    name: "RUNE (THORChain)",
    chain: "THOR",
    chainName: "THORChain",
    decimals: 8,
    priceUsd: 4.5,
    nearAssetId: null,
    mayaAssetId: "THOR.RUNE",
    supportsBuy: false,
    supportsSell: true,
    halted: false,
    exampleAddress: "thor1q2w3e4r5t6y7u8i9o0p1a2s3d4f5g6h7j8k9l0",
  },
  {
    id: "MAYA.CACAO",
    symbol: "CACAO",
    name: "Fixture CACAO on Maya",
    chain: "MAYA",
    chainName: "Maya",
    decimals: 10,
    priceUsd: 0.42,
    nearAssetId: null,
    mayaAssetId: "MAYA.CACAO",
    supportsBuy: false,
    supportsSell: true,
    halted: false,
    exampleAddress: "maya1q2w3e4r5t6y7u8i9o0p1a2s3d4f5g6h7j8k9l0",
  },
  {
    id: "XRP.XRP",
    symbol: "XRP",
    name: XRP_NAME,
    chain: "XRP",
    chainName: XRP_NAME,
    decimals: 6,
    priceUsd: 2.5,
    nearAssetId: "nep141:xrp.omft.near",
    mayaAssetId: null,
    supportsBuy: true,
    supportsSell: true,
    halted: false,
    exampleAddress: XRP_ADDRESS,
  },
  {
    id: "TON.GRAM",
    symbol: "GRAM",
    name: "GRAM (TON)",
    chain: "TON",
    chainName: "TON",
    decimals: 9,
    priceUsd: 0.75,
    nearAssetId: "nep245:ton-fixture-gram",
    mayaAssetId: null,
    supportsBuy: true,
    supportsSell: true,
    halted: false,
    exampleAddress: "EQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAM9c",
  },
  {
    id: LINK_TOKENS.find((t) => t.chain === "TON")!.assetId,
    symbol: "USDT",
    name: "USDT (TON)",
    chain: "TON",
    chainName: "TON",
    decimals: 6,
    priceUsd: 1,
    nearAssetId: "nep245:ton-fixture-usdt",
    mayaAssetId: null,
    supportsBuy: true,
    supportsSell: true,
    halted: false,
    exampleAddress: "EQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAM9c",
  },
  {
    id: "UNKNOWN.UNKNOWN",
    symbol: "UNK",
    name: "Unknown chain coin",
    chain: "UNKNOWN",
    chainName: "Unknown",
    decimals: 8,
    priceUsd: 1,
    nearAssetId: "nep141:unknown.fixture",
    mayaAssetId: null,
    supportsBuy: false,
    supportsSell: true,
    halted: false,
    exampleAddress: null,
  },
];

type DexState = {
  seq: number;
  /** Live Sell quotes issued, by `sellQuoteKey`. */
  quotes: Map<string, { quote: DexQuote; toAddress: string; symbol: string; chain: string }>;
  /** Sell deposit drafts: draft handle → quote key. */
  drafts: Map<number, string>;
  /** The transaction that paid each quote (the engine's invoice binding). */
  paid: Map<string, string>;
};

const sellQuoteKey = (depositAddress: string, amountDuffs: number, memo: string | null, expiresAt: number) =>
  [depositAddress.trim(), amountDuffs, memo?.trim() ?? "", expiresAt].join("\n");

const toDuffs = (amount: string) => Math.round(Number(amount) * 1e8);

const ALREADY_PAID = "A payment for this swap quote is already recorded.";

const states = new WeakMap<World, DexState>();

function dexState(world: World): DexState {
  if (world.launch.network.kind !== "mainnet") {
    throw fail("Fixture DEX requires mainnet.");
  }
  let s = states.get(world);
  if (!s) {
    s = { seq: 0, quotes: new Map(), drafts: new Map(), paid: new Map() };
    states.set(world, s);
  }
  return s;
}

function walletOrders(world: World, walletId: string): DexOrder[] {
  const saved = (world.swapOrders ??= {});
  return (saved[walletId] ??= []);
}

function fmtAmount(n: number, maxDecimals = 6): string {
  return n.toFixed(maxDecimals).replace(/\.?0+$/, "") || "0";
}

function nextStatus(status: DexOrder["status"], short: boolean): DexOrder["status"] {
  switch (status) {
    case "awaitingDeposit":
      return short ? "incomplete" : "pending";
    case "incomplete":
      return "refunded";
    case "pending":
      return "swapping";
    case "swapping":
      return "completed";
    default:
      return status;
  }
}

function reconcileFixtureBuyOrders(orders: DexOrder[], walletId: string, world: World) {
  const wallet = world.wallets.find((w) => w.summary.walletId === walletId);
  if (!wallet) return;
  const claimed = new Set<string>();
  for (const o of orders) {
    if (o.direction === "buy" && o.status !== "awaitingDeposit" && o.status !== "pending" && o.status !== "swapping") {
      if (o.dashTxid) claimed.add(o.dashTxid.toLowerCase());
      if (o.outboundTxHash) claimed.add(o.outboundTxHash.toLowerCase());
    }
  }
  for (const order of orders) {
    if (order.direction !== "buy" || (order.status !== "awaitingDeposit" && order.status !== "pending" && order.status !== "swapping")) {
      continue;
    }
    const expDuffs = Math.round(Number(order.expectedToAmount) * 1e8);
    if (!Number.isFinite(expDuffs) || expDuffs <= 0) continue;
    const hit = wallet.rows.find(
      (r) =>
        r.amount > 0 &&
        r.address === order.toAddress &&
        (r.status.instantLocked || r.status.confirmations > 0) &&
        !claimed.has(r.txid.toLowerCase()) &&
        r.amount >= Math.floor(expDuffs * 0.9) &&
        r.amount <= Math.ceil(expDuffs * 1.1),
    );
    if (hit) {
      claimed.add(hit.txid.toLowerCase());
      order.status = "completed";
      order.dashTxid = hit.txid;
      order.actualToAmount = fmtAmount(hit.amount / 1e8, 8);
      order.updatedAt = Math.floor(Date.now() / 1000);
    }
  }
}

function quoteWith(world: World, state: DexState, walletId: string, request: DexQuoteRequest): DexQuote {
  const asset = (world.dexAssets ?? FIXTURE_ASSETS).find((a) => a.id.toUpperCase() === request.assetId.toUpperCase());
  if (!asset) throw fail("Selected swap asset is not available.");
  if (world.dexAddressRefusal && request.address) {
    const role = request.direction === "buy" ? "refund" : "destination";
    throw fail(world.dexAddressRefusal, { kind: "dexAddressRefused", role, permanent: false });
  }
  const amt = Number(request.amount);
  if (!Number.isFinite(amt) || amt <= 0) throw fail("Enter a positive amount.");
  if (request.dry && !asset.exampleAddress && !request.address?.trim()) {
    throw fail(request.direction === "sell" ? "Enter a destination address to quote this asset." : "Enter a refund address to quote this asset.");
  }

  const now = Math.floor(Date.now() / 1000);
  const expiresAt = now + 1_800;

  if (request.direction === "buy") {
    if (!asset.supportsBuy) throw fail("Buying Dash with this asset is not supported (Maya-only asset).");
    if (asset.chain === "BTC" && request.address === REFUSED_ADDRESS) throw refusedAddress("refund");
    const minimum = NEAR_BUY_MINIMUMS[asset.id];
    if (minimum !== undefined && amt < minimum) {
      throw fail(`The minimum for this swap is ${fmtAmount(minimum, asset.decimals)} ${asset.symbol}.`);
    }
    if (!request.dry || request.address?.trim()) {
      const err = validateDexAddress(asset.chain, request.address ?? "");
      if (err) throw fail(err);
    }
    const usd = amt * asset.priceUsd;
    const expectedDash = (usd / DASH_PRICE_USD) * 0.994;
    const minDash = expectedDash * 0.99;
    const depositAddr = asset.exampleAddress ?? "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
    let orderId: string | null = null;

    if (!request.dry) {
      state.seq += 1;
      const uniqueAddr = `${depositAddr}`;
      const id = `fixture-buy-${state.seq}`;
      const order: DexOrder = {
        id,
        direction: "buy",
        provider: "near",
        assetId: asset.id,
        symbol: asset.symbol,
        chain: asset.chain,
        fromAmount: fmtAmount(amt, 8),
        expectedToAmount: fmtAmount(expectedDash, 6),
        actualToAmount: null,
        toAddress: NEAR_DASH_DEPOSIT,
        refundAddress: request.address ?? null,
        depositAddress: uniqueAddr,
        depositMemo: null,
        dashTxid: null,
        outboundTxHash: null,
        explorerUrl: `https://explorer.near-intents.org/transactions/${uniqueAddr}`,
        refundReason: null,
        status: "awaitingDeposit",
        createdAt: now,
        expiresAt,
        updatedAt: now,
      };
      walletOrders(world, walletId).unshift(order);
      orderId = id;
    }

    return {
      direction: "buy",
      provider: "near",
      assetId: asset.id,
      fromAmount: fmtAmount(amt, 8),
      expectedToAmount: fmtAmount(expectedDash, 6),
      minToAmount: fmtAmount(minDash, 6),
      estimatedSeconds: 45,
      feeSummary: null,
      assetPriceUsd: asset.priceUsd,
      requiresMemo: false,
      depositAddress: request.dry ? null : depositAddr,
      depositMemo: null,
      expiresAt,
      orderId,
    };
  }

  // Sell DASH -> external asset
  if (asset.chain === "BTC" && request.address === REFUSED_ADDRESS) throw refusedAddress("destination");
  if (!request.dry || request.address?.trim()) {
    const err = validateDexAddress(asset.chain, request.address ?? "");
    if (err) throw fail(err);
  }
  if (request.exactOutput && !asset.nearAssetId) throw fail("Fixed receive amounts require a NEAR Intents route.");
  const rate = DASH_PRICE_USD / asset.priceUsd * (world.dexPayoutShare ?? 0.994);
  const fromAmount = request.exactOutput ? fmtAmount(Math.ceil(amt / rate * 1.02 * 1e8) / 1e8, 8) : fmtAmount(amt, 8);
  const expectedOut = amt * rate;
  const minOut = expectedOut * 0.99;
  const useMaya = !request.exactOutput && (asset.nearAssetId === null || (asset.mayaAssetId !== null && world.dexSellProvider === "maya"));
  const min = useMaya ? 10_000 : asset.id.startsWith("ARB.USDC-") ? 200_000 : 0;
  const max = asset.id.startsWith("ARB.USDC-") ? 100 * 100_000_000 : null;
  const amountDuffs = toDuffs(fromAmount);
  if (amountDuffs < min || (max !== null && amountDuffs > max)) {
    throw {
      ...fail("Swap amount outside the provider limits."),
      data: { kind: "dexSellLimit", duffs: amountDuffs < min ? min : max!, minimum: amountDuffs < min },
    } satisfies AppError;
  }
  const provider = useMaya ? "maya" : "near";
  const destAddr = request.address?.trim() || asset.exampleAddress || "";
  const memo = useMaya ? `=:${asset.chain}.${asset.symbol}:${destAddr}:${Math.floor(minOut * 1e8)}/1/0` : null;
  const depositAddress = useMaya ? MAYA_DASH_VAULT : NEAR_DASH_DEPOSIT;
  const quote: DexQuote = {
    direction: "sell",
    provider,
    assetId: asset.id,
    fromAmount,
    expectedToAmount: request.exactOutput ? request.amount : fmtAmount(expectedOut, 6),
    minToAmount: request.exactOutput ? request.amount : fmtAmount(minOut, 6),
    estimatedSeconds: useMaya ? 120 : 35,
    feeSummary: `${fmtAmount((request.exactOutput ? amt : expectedOut) * 0.004, 8)} ${asset.symbol}`,
    assetPriceUsd: asset.priceUsd,
    requiresMemo: memo !== null,
    depositAddress: request.dry ? null : depositAddress,
    depositMemo: memo,
    expiresAt,
    orderId: null,
  };
  if (!request.dry) {
    state.quotes.set(sellQuoteKey(depositAddress, amountDuffs, memo, expiresAt), { quote, toAddress: destAddr, symbol: asset.symbol, chain: asset.chain });
  }
  return quote;
}

/** The order dw-app saves before it sends a Sell deposit. */
function sellOrder(state: DexState, key: string, txid: string): DexOrder {
  const { quote, toAddress, symbol, chain } = state.quotes.get(key)!;
  const now = Math.floor(Date.now() / 1000);
  return {
    id: txid,
    direction: "sell",
    provider: quote.provider,
    assetId: quote.assetId,
    symbol,
    chain,
    fromAmount: quote.fromAmount,
    expectedToAmount: quote.expectedToAmount,
    actualToAmount: null,
    toAddress,
    refundAddress: SELL_REFUND_ADDRESS,
    depositAddress: quote.depositAddress!,
    depositMemo: quote.depositMemo,
    dashTxid: txid,
    outboundTxHash: null,
    explorerUrl:
      quote.provider === "near"
        ? `https://explorer.near-intents.org/transactions/${quote.depositAddress}`
        : `https://www.mayascan.org/tx/${txid.toUpperCase()}`,
    refundReason: null,
    status: "awaitingDeposit",
    createdAt: now,
    expiresAt: quote.expiresAt,
    updatedAt: now,
  };
}

export function dexHandlers(send: Handlers): Handlers {
  const handlers: Handlers = {
    dex_assets: (_, { world }): DexCatalog => {
      dexState(world);
      if (!world.dexAssets) world.dexAssets = FIXTURE_ASSETS;
      return {
        assets: world.dexAssets,
        dashPriceUsd: DASH_PRICE_USD,
        mayaGlobalHalt: false,
        nearError: null,
      };
    },

    dex_quote: ({ walletId, request }, { world }) => quoteWith(world, dexState(world), walletId, request),

    // The preview on a network where swaps don't run: the same assets, a dry quote, nothing kept.
    dex_preview_assets: (): DexCatalog => ({ assets: FIXTURE_ASSETS, dashPriceUsd: DASH_PRICE_USD, mayaGlobalHalt: false, nearError: null }),
    dex_preview_quote: ({ request }, { world }) =>
      quoteWith(world, { seq: 0, quotes: new Map(), drafts: new Map(), paid: new Map() }, "preview", { ...request, dry: true }),

    dex_sell_max: ({ walletId, assetId, address, limit, moved, alone }, ctx) => {
      const gross = alone ? 0 : send.max_spendable!({ walletId, source: { kind: "any" }, fee: { kind: "recommended", targetBlocks: 6 } }, ctx);
      const extra = moved ?? 0;
      if (gross === 0 && extra === 0) return null;
      const capacity = (depositAddress: string, memo: string | null) => {
        const counted = gross > SMALL_CHANGE ? gross : 0;
        if (extra === 0) return ownCapacity(depositAddress, memo);
        // Too little for a deposit of its own (dust): Shielded pays alone, as dw-app's `holds_too_little`.
        if (counted === 0) return extra;
        return Math.max(ownCapacity(depositAddress, memo), counted + extra);
      };
      const ownCapacity = (depositAddress: string, memo: string | null) => {
        const draft = send.new_tx_draft!({ walletId }, ctx);
        try {
          send.draft_set_recipients!({ draft, recipients: [{
            address: depositAddress, amount: gross, subtractFeeFromAmount: true, label: null, message: null,
          }] }, ctx);
          if (memo) ctx.world.send.drafts[draft]!.swapMemo = memo;
          return send.draft_estimate!({ draft }, ctx).totalSent;
        } finally {
          send.close_draft!({ draft }, ctx);
        }
      };
      let amount = Math.min(capacity(NEAR_DASH_DEPOSIT, null), limit ?? Infinity);
      for (let i = 0; i < 4; i += 1) {
        try {
          const quote = handlers.dex_quote!({ walletId, request: {
            direction: "sell", assetId, address, amount: fmtAmount(amount / 100_000_000, 8), dry: limit === null,
          } }, ctx);
          if (!quote.depositMemo) return quote;
          const net = capacity(MAYA_DASH_VAULT, quote.depositMemo);
          if (amount <= net) return quote;
          amount = net;
        } catch (e) {
          const bound = (e as AppError).data;
          if (bound?.kind !== "dexSellLimit" || bound.minimum || bound.duffs >= amount) throw e;
          amount = bound.duffs;
        }
      }
      throw fail("Swap route changed. Try again.");
    },

    dex_orders: ({ walletId }, { world }) => {
      dexState(world);
      const list = walletOrders(world, walletId);
      reconcileFixtureBuyOrders(list, walletId, world);
      return list.map((o) => ({ ...o }));
    },

    dex_refresh_order: ({ walletId, orderId }, { world }) => {
      dexState(world);
      const list = walletOrders(world, walletId);
      const order = list.find((o) => o.id === orderId);
      if (!order) throw fail("Swap order not found for this wallet.");
      order.status = nextStatus(order.status, world.dexShortDeposit === true);
      if (order.status === "refunded") order.refundReason = "PARTIAL_DEPOSIT";
      order.updatedAt = Math.floor(Date.now() / 1000);
      if (order.status === "completed") {
        order.actualToAmount = order.expectedToAmount;
        if (order.direction === "buy") {
          order.dashTxid = "cd".repeat(32);
        }
        order.outboundTxHash = "ab".repeat(32);
      }
      return { ...order };
    },

    dex_prepare_sell_draft: ({ walletId, depositAddress, amountDuffs, memo, expiresAt }, ctx) => {
      const state = dexState(ctx.world);
      if (expiresAt <= Math.floor(Date.now() / 1000)) throw fail("This swap quote has expired. Refresh the quote and try again.");
      const key = sellQuoteKey(depositAddress, amountDuffs, memo, expiresAt);
      if (!state.quotes.has(key)) throw fail("This swap quote changed. Review the swap again.");
      if (state.paid.has(key)) throw fail(ALREADY_PAID);
      const handle = send.new_tx_draft!({ walletId }, ctx);
      state.drafts.set(handle, key);
      if (memo) ctx.world.send.drafts[handle].swapMemo = memo;
      ctx.world.send.drafts[handle].smallChangeToFee = true;
      send.draft_set_recipients!(
        {
          draft: handle,
          recipients: [
            {
              address: depositAddress,
              amount: amountDuffs,
              subtractFeeFromAmount: false,
              label: null,
              message: null,
            },
          ],
        },
        ctx,
      );
      return handle;
    },

    dex_sell_broadcast: ({ draft, prepared }, ctx) => {
      const state = dexState(ctx.world);
      const key = state.drafts.get(draft);
      const tx = ctx.world.send.prepared[prepared];
      if (key === undefined || !tx || tx.draft !== draft) throw fail("This draft is not a swap deposit.");
      const paid = state.paid.get(key);
      if (paid && paid !== tx.summary.txid) throw fail(ALREADY_PAID);
      const { txid } = tx.summary;
      const orders = walletOrders(ctx.world, ctx.world.send.drafts[draft].walletId);
      if (!orders.some((o) => o.id === txid)) orders.unshift(sellOrder(state, key, txid));
      state.paid.set(key, txid);
      try {
        const outcome = send.draft_broadcast!({ draft, prepared }, ctx);
        orders.find((o) => o.id === txid)!.status = "pending";
        return outcome;
      } catch (e) {
        if (!tx.handedOver) {
          state.paid.delete(key);
          orders.splice(orders.findIndex((o) => o.id === txid), 1);
        }
        throw e;
      }
    },

    dex_open_explorer: ({ url }, { world }) => {
      dexState(world);
      if (!/^https:\/\/(explorer\.near-intents\.org|(?:www\.)?mayascan\.org)\//i.test(url)) {
        throw fail("Explorer host is not recognized.");
      }
      return null;
    },
  };
  return handlers;
}
