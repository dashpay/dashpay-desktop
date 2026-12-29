// The exported icons the screens use (Resources/Icons, listed in Resources/Tokens/tokens.json).
// Imported one by one so the bundle carries only these. Ids match tokens.generated.ts.
//
// The one place raster or vector is chosen: a regular window draws these PNGs (its pixels stay the
// desktop's); the compact layout (a phone) draws each id from the vector set in icons/vector.tsx,
// as VECTOR_ICONS maps it, sharp at 3x. The Dash glyph's mask is its SVG, the wordmark's the
// official PNG at 3x.

import type { IconId } from "../styles/tokens.generated";
import dashCurrency from "@icons/glyph-dash-currency@2x.png";
import txReceived from "@icons/tx-received@2x.png";
import txReceivedDark from "@icons/tx-received-dark@2x.png";
import txSent from "@icons/tx-sent@2x.png";
import txSentDark from "@icons/tx-sent-dark@2x.png";
import txInternal from "@icons/tx-internal-transfer@2x.png";
import txInternalDark from "@icons/tx-internal-transfer-dark@2x.png";
import txMixing from "@icons/tx-mixing@2x.png";
import txMixingDark from "@icons/tx-mixing-dark@2x.png";
import txError from "@icons/tx-error@2x.png";
import txErrorDark from "@icons/tx-error-dark@2x.png";
import txMining from "@icons/tx-mining@2x.png";
import txMiningDark from "@icons/tx-mining-dark@2x.png";
import txAll from "@icons/tx-all@2x.png";
import txAllDark from "@icons/tx-all-dark@2x.png";
import txDetailReceived from "./icons/tx-detail-received.svg";
import txDetailReceivedDark from "./icons/tx-detail-received-dark.svg";
import txDetailSent from "./icons/tx-detail-sent.svg";
import txDetailSentDark from "./icons/tx-detail-sent-dark.svg";
import txDetailError from "./icons/tx-detail-error.svg";
import txDetailErrorDark from "./icons/tx-detail-error-dark.svg";
import shortcutReceive from "@icons/shortcut-receive@2x.png";
import shortcutSend from "@icons/shortcut-send@2x.png";
import shortcutScanQR from "@icons/shortcut-scan-qr@2x.png";
import shortcutBackup from "@icons/shortcut-backup@2x.png";
import dashLogo from "@icons/brand-dash-logo@2x.png";
import copy from "@icons/action-copy@2x.png";
import messageWarning from "@icons/message-warning@3x.png";
import searchMagnifyingGlass from "@icons/form-search@2x.png";
import searchMagnifyingGlassDark from "@icons/form-search-dark@2x.png";
import coinjoin from "@icons/coinjoin@2x.png";
import coinjoinMixing from "@icons/coinjoin-mixing@2x.png";
import coinjoinShuffle from "@icons/coinjoin-shuffle@2x.png";
import coinjoinProtected from "@icons/coinjoin-protected@2x.png";
import transfer from "@icons/action-transfer@2x.png";
import transferDark from "@icons/action-transfer-dark@2x.png";
import dashGlyphVector from "./icons/vector/dash-glyph.svg";
import dashLogo3x from "@icons/brand-dash-logo@3x.png";
import type { VectorName, VectorTone } from "./icons/vector";

export interface IconFiles {
  light: string;
  dark?: string;
}

export const iconFiles = {
  dashCurrency: { light: dashCurrency },
  txReceived: { light: txReceived, dark: txReceivedDark },
  txSent: { light: txSent, dark: txSentDark },
  txInternalTransfer: { light: txInternal, dark: txInternalDark },
  txMixing: { light: txMixing, dark: txMixingDark },
  txError: { light: txError, dark: txErrorDark },
  txMining: { light: txMining, dark: txMiningDark },
  txAll: { light: txAll, dark: txAllDark },
  txDetailReceived: { light: txDetailReceived, dark: txDetailReceivedDark },
  txDetailSent: { light: txDetailSent, dark: txDetailSentDark },
  txDetailError: { light: txDetailError, dark: txDetailErrorDark },
  shortcutReceive: { light: shortcutReceive },
  shortcutSend: { light: shortcutSend },
  shortcutScanQR: { light: shortcutScanQR },
  shortcutBackup: { light: shortcutBackup },
  dashLogo: { light: dashLogo },
  copy: { light: copy },
  messageWarning: { light: messageWarning },
  searchMagnifyingGlass: { light: searchMagnifyingGlass, dark: searchMagnifyingGlassDark },
  coinjoin: { light: coinjoin },
  coinjoinMixing: { light: coinjoinMixing },
  coinjoinShuffle: { light: coinjoinShuffle },
  coinjoinProtected: { light: coinjoinProtected },
  transfer: { light: transfer, dark: transferDark },
} satisfies Partial<Record<IconId, IconFiles>>;

export type UsedIcon = keyof typeof iconFiles;

/** The masks' sharp forms, which the compact layout's stylesheet uses in place of the @2x PNGs: the
 * Dash mark's vector, and the official wordmark at 3x (a brand asset is never traced or redrawn). */
export const vectorMasks = { dashCurrency: dashGlyphVector, dashLogo: dashLogo3x };

/** How the phone draws each id: a glyph alone in the text colour (`plain`), or on a circle (`disc`
 * filled in its tone, `tint` washed in it); `badgeFrom`: tinted at that size and up. The two masks
 * are drawn by `vectorMasks`. */
export type VectorIconSpec = { glyph: VectorName; look: "plain" | "disc" | "tint"; tone?: VectorTone; badgeFrom?: number };

export const VECTOR_ICONS: Record<Exclude<UsedIcon, "dashCurrency" | "dashLogo">, VectorIconSpec> = {
  txReceived: { glyph: "receive", look: "tint", tone: "success" },
  txSent: { glyph: "send", look: "tint", tone: "accent" },
  txInternalTransfer: { glyph: "transfer", look: "tint", tone: "accent" },
  txMixing: { glyph: "shuffle", look: "tint", tone: "mixing" },
  txError: { glyph: "cross", look: "tint", tone: "danger" },
  txMining: { glyph: "star", look: "tint", tone: "reward" },
  txAll: { glyph: "list", look: "tint", tone: "accent" },
  txDetailReceived: { glyph: "receive", look: "tint", tone: "success" },
  txDetailSent: { glyph: "send", look: "tint", tone: "accent" },
  txDetailError: { glyph: "cross", look: "tint", tone: "danger" },
  // Home's shortcuts: four peers, one tinted disc each, Receive in green and the rest in blue.
  shortcutReceive: { glyph: "receive", look: "tint", tone: "success" },
  shortcutSend: { glyph: "send", look: "tint", tone: "accent" },
  shortcutScanQR: { glyph: "scan", look: "tint", tone: "accent" },
  shortcutBackup: { glyph: "backup", look: "tint", tone: "accent" },
  copy: { glyph: "copy", look: "plain" },
  messageWarning: { glyph: "warning", look: "tint", tone: "reward" },
  searchMagnifyingGlass: { glyph: "search", look: "plain" },
  coinjoin: { glyph: "coinJoin", look: "tint", tone: "mixing" },
  coinjoinMixing: { glyph: "shuffle", look: "tint", tone: "mixing" },
  coinjoinShuffle: { glyph: "shuffle", look: "tint", tone: "mixing" },
  coinjoinProtected: { glyph: "security", look: "tint", tone: "success" },
  // Plain in a row or a button; Home's shortcut draws it at 46, tinted like its neighbours.
  transfer: { glyph: "transfer", look: "plain", tone: "accent", badgeFrom: 40 },
};
