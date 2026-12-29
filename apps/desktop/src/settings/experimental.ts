import type { NetworkInfo, NetworkKind, UiSettings } from "../api/generated/types";
import type { RowTone } from "../components/adaptive";
import type { VectorName } from "../components/icons/vector";

export const EXP = {
  protxSending: "protxSending",
  sharedMasternodeSends: "sharedMasternodeSends",
  coinjoinConversions: "coinjoinConversions",
  platformAddressSends: "platformAddressSends",
  identityToPlatformAddresses: "identityToPlatformAddresses",
  platformRegistration: "platformRegistration",
  shieldedRegistration: "shieldedRegistration",
  platformContactPayment: "platformContactPayment",
  shieldedRemainderRecover: "shieldedRemainderRecover",
  shieldedSpends: "shieldedSpends",
  ctxRequestPay: "ctxRequestPay",
} as const;

export type ExperimentalFeatureId = (typeof EXP)[keyof typeof EXP];

export interface ExperimentalFeatureSpec {
  id: ExperimentalFeatureId;
  icon: VectorName;
  tone: RowTone;
  defaultFor: (kind: NetworkKind) => boolean;
}

const offOnMainnet = (kind: NetworkKind): boolean => kind !== "mainnet";

export const EXPERIMENTAL_FEATURES: readonly ExperimentalFeatureSpec[] = [
  { id: "protxSending", icon: "masternodes", tone: "blue", defaultFor: offOnMainnet },
  { id: "sharedMasternodeSends", icon: "masternodes", tone: "deep", defaultFor: offOnMainnet },
  { id: "coinjoinConversions", icon: "coinJoin", tone: "green", defaultFor: offOnMainnet },
  { id: "platformAddressSends", icon: "transfer", tone: "blue", defaultFor: () => true },
  { id: "identityToPlatformAddresses", icon: "transfer", tone: "gray", defaultFor: offOnMainnet },
  { id: "platformRegistration", icon: "person", tone: "blue", defaultFor: offOnMainnet },
  { id: "shieldedRegistration", icon: "security", tone: "deep", defaultFor: () => true },
  { id: "platformContactPayment", icon: "payContact", tone: "green", defaultFor: offOnMainnet },
  { id: "shieldedRemainderRecover", icon: "sync", tone: "orange", defaultFor: offOnMainnet },
  { id: "shieldedSpends", icon: "security", tone: "blue", defaultFor: (kind) => kind === "mainnet" || kind === "testnet" },
  { id: "ctxRequestPay", icon: "giftCard", tone: "orange", defaultFor: () => true },
];

const FEATURE_MAP = new Map<ExperimentalFeatureId, ExperimentalFeatureSpec>(
  EXPERIMENTAL_FEATURES.map((f) => [f.id, f]),
);

export function featureDefault(feature: ExperimentalFeatureId, kind: NetworkKind): boolean {
  return FEATURE_MAP.get(feature)?.defaultFor(kind) ?? false;
}

export function experimentalOverride(
  prefs: Pick<UiSettings, "experimentalOverrides"> | null | undefined,
  networkDir: string,
  feature: ExperimentalFeatureId,
): boolean | undefined {
  const value = prefs?.experimentalOverrides?.[networkDir]?.[feature];
  return typeof value === "boolean" ? value : undefined;
}

export function isExperimentalEnabled(
  prefs: Pick<UiSettings, "experimentalOverrides"> | null | undefined,
  network: { kind: NetworkKind; dirName?: string } | null | undefined,
  feature: ExperimentalFeatureId,
): boolean {
  if (!network) return false;
  const override = experimentalOverride(prefs, network.dirName ?? network.kind, feature);
  return override !== undefined ? override : featureDefault(feature, network.kind);
}

export function withExperimentalOverride(
  current: UiSettings["experimentalOverrides"] | undefined,
  network: Pick<NetworkInfo, "kind" | "dirName">,
  feature: ExperimentalFeatureId,
  enabled: boolean,
): UiSettings["experimentalOverrides"] {
  const next: UiSettings["experimentalOverrides"] = {};
  for (const [net, entries] of Object.entries(current ?? {})) {
    if (entries) next[net] = { ...entries };
  }
  const bucket = { ...(next[network.dirName] ?? {}) };
  if (enabled === featureDefault(feature, network.kind)) {
    delete bucket[feature];
  } else {
    bucket[feature] = enabled;
  }
  if (Object.keys(bucket).length === 0) {
    delete next[network.dirName];
  } else {
    next[network.dirName] = bucket;
  }
  return next;
}

export function withoutNetworkOverrides(
  current: UiSettings["experimentalOverrides"] | undefined,
  networkDir: string,
): UiSettings["experimentalOverrides"] {
  const next: UiSettings["experimentalOverrides"] = {};
  for (const [net, entries] of Object.entries(current ?? {})) {
    if (!entries) continue;
    if (net !== networkDir) {
      next[net] = { ...entries };
      continue;
    }
    const kept: Record<string, boolean> = {};
    for (const [key, value] of Object.entries(entries)) {
      if (!FEATURE_MAP.has(key as ExperimentalFeatureId) && typeof value === "boolean") {
        kept[key] = value;
      }
    }
    if (Object.keys(kept).length > 0) next[net] = kept;
  }
  return next;
}

export function networkOverrideCount(
  prefs: Pick<UiSettings, "experimentalOverrides"> | null | undefined,
  network: Pick<NetworkInfo, "kind" | "dirName">,
): number {
  let count = 0;
  for (const feature of EXPERIMENTAL_FEATURES) {
    const override = experimentalOverride(prefs, network.dirName, feature.id);
    if (override !== undefined && override !== feature.defaultFor(network.kind)) count += 1;
  }
  return count;
}
