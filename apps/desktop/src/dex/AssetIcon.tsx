const ICON_MODULES = import.meta.glob<string>("./icons/*.svg", { eager: true, import: "default" });

const ICON_URLS: Record<string, string> = {};
for (const [path, url] of Object.entries(ICON_MODULES)) {
  const name = path.split("/").pop()?.replace(/\.svg$/i, "").toUpperCase();
  if (name) ICON_URLS[name] = url;
}

const FALLBACK_TOKENS = [
  "var(--dw-c-blue)",
  "var(--dw-c-green)",
  "var(--dw-c-orange)",
  "var(--dw-c-light-blue)",
  "var(--dw-c-button-filled-red-background)",
];

function hashToken(key: string): string {
  let h = 0;
  for (let i = 0; i < key.length; i++) h = ((h << 5) - h + key.charCodeAt(i)) | 0;
  return FALLBACK_TOKENS[Math.abs(h) % FALLBACK_TOKENS.length]!;
}

const SYMBOL_ALIAS: Record<string, string> = {
  WETH: "ETH",
  STETH: "ETH",
  WSTETH: "ETH",
  CBETH: "ETH",
  RETH: "ETH",
  CBTC: "BTC",
  CBBTC: "BTC",
  TBTC: "BTC",
  WSOL: "SOL",
  MATIC: "POL",
  WMATIC: "POL",
  WAVAX: "AVAX",
  WBNB: "BNB",
  WNEAR: "NEAR",
  USDCE: "USDC",
  "USDC.E": "USDC",
  USDBC: "USDC",
  USDTE: "USDT",
  "USDT.E": "USDT",
  TRON: "TRX",
  GRAM: "TON",
  BSC: "BNB",
  THOR: "RUNE",
  MAYA: "CACAO",
};

const CHAIN_BADGE: Record<string, string> = {
  BTC: "BTC",
  ETH: "ETH",
  SOL: "SOL",
  ARB: "ARB",
  BASE: "BASE",
  OP: "OP",
  POL: "POL",
  MATIC: "POL",
  AVAX: "AVAX",
  BSC: "BNB",
  BNB: "BNB",
  TRON: "TRX",
  TRX: "TRX",
  TON: "TON",
  SUI: "SUI",
  NEAR: "NEAR",
  LTC: "LTC",
  DOGE: "DOGE",
  BCH: "BCH",
  ZEC: "ZEC",
  XRP: "XRP",
  ADA: "ADA",
  THOR: "RUNE",
  MAYA: "CACAO",
  GNO: "GNO",
  STRK: "STRK",
  BERA: "BERA",
  MONAD: "MONAD",
  KUJI: "KUJI",
  STELLAR: "XLM",
  XLM: "XLM",
  XLAYER: "XLAYER",
  DASH: "DASH",
};

const asciiUpper = (s: string): string => s.replace(/[a-z]/g, (c) => c.toUpperCase());

export function resolveAssetBadge(symbol: string): string | null {
  const upper = asciiUpper(symbol.trim());
  const key = ICON_URLS[upper] ? upper : SYMBOL_ALIAS[upper];
  return key ? ICON_URLS[key] ?? null : null;
}

export function resolveChainBadge(chain: string): string | null {
  const upper = asciiUpper(chain.trim());
  const key = CHAIN_BADGE[upper];
  return key ? ICON_URLS[key] ?? null : null;
}

function CoinVisual({
  src,
  fallbackLabel,
  fallbackKey,
  size,
}: {
  src: string | null;
  fallbackLabel: string;
  fallbackKey: string;
  size: number;
}) {
  if (src) {
    return (
      <img
        src={src}
        alt=""
        width={size}
        height={size}
        draggable={false}
        style={{ width: size, height: size, display: "block", borderRadius: "50%" }}
      />
    );
  }
  const short = fallbackLabel.slice(0, 3).toUpperCase();
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 32 32"
      aria-hidden="true"
      style={{ color: "var(--dw-c-button-filled-blue-content)", display: "block" }}
    >
      <circle cx="16" cy="16" r="16" fill={hashToken(fallbackKey)} />
      <text
        x="16"
        y="16"
        textAnchor="middle"
        dominantBaseline="central"
        fill="currentColor"
        fontSize={short.length <= 2 ? 12 : 9.5}
        fontWeight="700"
        fontFamily="var(--dw-font-family)"
        letterSpacing="-0.03em"
      >
        {short}
      </text>
    </svg>
  );
}

/**
 * Crypto asset icon (big) with its network/chain icon (small) superimposed at bottom-right.
 * All icons are bundled local SVGs (zero external network fetches; satisfies `img-src 'self' data:`).
 */
export function AssetIcon({
  symbol,
  chain,
  size = 36,
  showNetwork = true,
}: {
  symbol: string;
  chain: string;
  size?: number;
  showNetwork?: boolean;
}) {
  const assetSrc = resolveAssetBadge(symbol);
  const chainSrc = resolveChainBadge(chain);
  const badgeSize = Math.max(11, Math.round(size * 0.44));

  return (
    <span
      className="dex-asset-icon"
      style={{ width: size, height: size }}
      aria-hidden="true"
      data-asset-symbol={asciiUpper(symbol)}
      data-asset-chain={asciiUpper(chain)}
    >
      <span className="dex-asset-icon-main">
        <CoinVisual src={assetSrc} fallbackLabel={symbol} fallbackKey={`asset:${asciiUpper(symbol)}`} size={size} />
      </span>
      {showNetwork && (
        <span
          className="dex-asset-icon-net"
          style={{ width: badgeSize, height: badgeSize }}
          title={chain}
        >
          <CoinVisual src={chainSrc} fallbackLabel={chain} fallbackKey={`chain:${asciiUpper(chain)}`} size={badgeSize} />
        </span>
      )}
    </span>
  );
}
