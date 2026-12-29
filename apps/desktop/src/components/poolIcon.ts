import type { Pool } from "../format/homeBalance";
import type { VectorName } from "./icons/vector";

/** Each balance's glyph: Home's balance rows and Transfer's menus. */
export const POOL_ICON: Record<Pool, VectorName> = { core: "wallet", mixing: "shuffle", mixed: "coinJoin", shielded: "security", platform: "layers" };
