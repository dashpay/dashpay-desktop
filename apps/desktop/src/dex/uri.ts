// Builds chain-specific deposit payment URIs for Buy-Dash QR codes (mirrors iOS/Android
// BIP-21, EIP-681, Solana Pay, Cardano CIP-13, Sui Payment Kit, and bare address fallback).

import type { DexAsset } from "../api/generated/types";

const EVM_CHAIN_IDS: Record<string, number> = {
  ETH: 1,
  OP: 10,
  BSC: 56,
  GNO: 100,
  POL: 137,
  BASE: 8453,
  ARB: 42161,
  AVAX: 43114,
};

function decimalToBaseUnits(amount: string, decimals: number): string | null {
  const s = amount.trim();
  if (!/^(?:\d+(?:\.\d*)?|\.\d+)$/.test(s)) return null;
  const [whole = "", frac = ""] = s.split(".");
  const padded = (frac + "0".repeat(decimals)).slice(0, decimals);
  const raw = ((whole || "0") + padded).replace(/^0+/, "");
  return raw || null;
}

function tokenContractOf(asset: Pick<DexAsset, "id">): string | null {
  const dash = asset.id.indexOf("-");
  if (dash < 0) return null;
  const contract = asset.id.slice(dash + 1).trim();
  return contract || null;
}

/**
 * Formats a wallet-scannable payment URI for depositing an external asset into a
 * NEAR Intents Buy-Dash deposit address. Falls back to the bare deposit address when
 * no standard URI scheme applies or when a memo is required.
 */
export function buildDepositUri(
  asset: Pick<DexAsset, "id" | "chain" | "decimals">,
  depositAddress: string,
  amount: string,
  depositMemo?: string | null,
): string {
  const addr = depositAddress.trim();
  const amt = amount.trim();
  if (!addr) return "";

  const chain = asset.chain.toUpperCase();
  const contract = tokenContractOf(asset);

  // If a memo/tag is required, bare address avoids wallets silently dropping the memo.
  if (depositMemo && depositMemo.trim() !== "") {
    return addr;
  }

  switch (chain) {
    case "BTC":
      return amt ? `bitcoin:${addr}?amount=${encodeURIComponent(amt)}` : `bitcoin:${addr}`;
    case "LTC":
      return amt ? `litecoin:${addr}?amount=${encodeURIComponent(amt)}` : `litecoin:${addr}`;
    case "DOGE":
      return amt ? `dogecoin:${addr}?amount=${encodeURIComponent(amt)}` : `dogecoin:${addr}`;
    case "BCH": {
      const clean = addr.replace(/^bitcoincash:/i, "");
      return amt ? `bitcoincash:${clean}?amount=${encodeURIComponent(amt)}` : `bitcoincash:${clean}`;
    }
    case "ZEC":
      return amt ? `zcash:${addr}?amount=${encodeURIComponent(amt)}` : `zcash:${addr}`;
    case "SOL": {
      const params = new URLSearchParams();
      if (amt) params.set("amount", amt);
      if (contract) params.set("spl-token", contract);
      const qs = params.toString();
      return qs ? `solana:${addr}?${qs}` : `solana:${addr}`;
    }
    case "ADA":
      return amt ? `web+cardano:${addr}?amount=${encodeURIComponent(amt)}` : `web+cardano:${addr}`;
    case "SUI": {
      const mist = decimalToBaseUnits(amt, asset.decimals);
      return mist ? `sui:pay?receiver=${encodeURIComponent(addr)}&amount=${mist}&coinType=${encodeURIComponent(contract ?? "0x2::sui::SUI")}` : addr;
    }
    default: {
      const chainId = EVM_CHAIN_IDS[chain];
      if (!chainId) return addr;
      const baseUnits = decimalToBaseUnits(amt, asset.decimals);
      if (contract && /^0x[0-9a-fA-F]{40}$/.test(contract)) {
        const params = new URLSearchParams({ address: addr });
        if (baseUnits) params.set("uint256", baseUnits);
        return `ethereum:${contract}@${chainId}/transfer?${params.toString()}`;
      }
      return baseUnits ? `ethereum:${addr}@${chainId}?value=${baseUnits}` : `ethereum:${addr}@${chainId}`;
    }
  }
}
