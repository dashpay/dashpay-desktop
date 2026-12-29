import type { WalletConnectVerifyStatus } from "../api/generated/types";
import { t } from "../i18n";

export const DASHEVO_MAINNET_CHAIN = "dashevo:evo1";
export const BIP122_MAINNET_CHAIN = "bip122:00000ffd590b1485b3caadc19b22e637";
export const DASHEVO_TESTNET_CHAIN = "dashevo:dash-testnet-51";
export const BIP122_TESTNET_CHAIN = "bip122:00000bafbc94add76cb75e2ec9289483";
export const METHOD_GET_IDENTITIES = "dashevo_getIdentities";
export const METHOD_APP_CONNECT = "dashevo_appConnect";

export function walletConnectNetworkSupported(kind: string): boolean {
  return kind === "testnet" || kind === "mainnet";
}

/** WalletConnect is unavailable on Windows; the backend refuses it there too. */
export function walletConnectPlatformSupported(userAgent: string = typeof navigator === "undefined" ? "" : navigator.userAgent): boolean {
  return !/Windows/i.test(userAgent);
}

/** Quick client-side syntax check before sending a pairing URI over IPC. */
export function isPlausiblePairingUri(raw: string): boolean {
  const s = raw.trim();
  if (!s.startsWith("wc:") || s.length > 4096) return false;
  const rest = s.slice(3);
  const qIdx = rest.indexOf("?");
  if (qIdx < 0) return false;
  const [topic, version] = rest.slice(0, qIdx).split("@");
  if (!topic || !/^[0-9a-fA-F]{64}$/.test(topic) || version !== "2") return false;
  const params = new URLSearchParams(rest.slice(qIdx + 1));
  const symKey = params.get("symKey") ?? "";
  return params.get("relay-protocol") === "irn" && /^[0-9a-fA-F]{64}$/.test(symKey);
}

export function chainDisplayName(chain: string): string {
  if (chain === DASHEVO_MAINNET_CHAIN) return t("walletconnect.chain.dashevoMainnet");
  if (chain === BIP122_MAINNET_CHAIN) return t("walletconnect.chain.bip122Mainnet");
  if (chain === DASHEVO_TESTNET_CHAIN) return t("walletconnect.chain.dashevoTestnet");
  if (chain === BIP122_TESTNET_CHAIN) return t("walletconnect.chain.bip122Testnet");
  return chain;
}

export function methodDisplayName(method: string): string {
  if (method === METHOD_GET_IDENTITIES) return t("walletconnect.method.getIdentities");
  if (method === METHOD_APP_CONNECT) return t("walletconnect.method.appConnect");
  return method;
}

export function verifyStatusText(status: WalletConnectVerifyStatus): string {
  return t(`walletconnect.verify.${status}`);
}

/** Suspicious proposals (`scam`, `domainMismatch`) make Reject the primary action and demote Approve. */
export function rejectIsPrimary(status: WalletConnectVerifyStatus): boolean {
  return status === "scam" || status === "domainMismatch";
}

export function peerInitial(name: string): string {
  const trimmed = name.trim();
  return trimmed.length > 0 ? trimmed[0].toUpperCase() : "?";
}

export function formatSessionExpiry(unixSeconds: number, locale?: string): string {
  if (!Number.isFinite(unixSeconds) || unixSeconds <= 0) return "";
  const formatted = new Intl.DateTimeFormat(locale, {
    dateStyle: "medium",
    timeStyle: "short",
  }).format(new Date(unixSeconds * 1000));
  return t("walletconnect.expiresAt", { date: formatted });
}


