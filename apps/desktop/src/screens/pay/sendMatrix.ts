import { t } from "../../i18n";
import type { RouteId } from "../../transfer/model";
import type { PaySource } from "./fromBalance";

export type SendDest = "core" | "shielded" | "platform";

export type PairRoute =
  | { kind: "direct" }
  | { kind: "twoStep" }
  | { kind: "coreToShielded" }
  | { kind: "moveFirst"; via: "shielded" | "platform"; move: RouteId | "mixedToShielded" }
  | { kind: "mixedToPlatform" };

export const SOURCES: readonly PaySource[] = ["core", "mixed", "shielded", "platform"];
export const DESTS: readonly SendDest[] = ["core", "shielded", "platform"];

/** How `source` pays an address of `dest`. */
export function pairRoute(source: PaySource, dest: SendDest): PairRoute {
  if (dest === "core") {
    if (source === "core" || source === "mixed") return { kind: "direct" };
    return { kind: "twoStep" };
  }
  if (source === "core" && dest === "shielded") return { kind: "coreToShielded" };
  if (source === dest) return { kind: "direct" };
  if (source === "mixed") return dest === "shielded" ? { kind: "moveFirst", via: "shielded", move: "mixedToShielded" } : { kind: "mixedToPlatform" };
  const move: RouteId = source === "core" ? "coreToPlatform" : source === "shielded" ? "shieldedToPlatform" : "platformToShielded";
  return { kind: "moveFirst", via: dest, move };
}

/** The Transfer move that comes first for `route`, or `null`. Mixed to Platform takes Mixed into Shielded. */
export function nextMove(route: PairRoute): RouteId | "mixedToShielded" | null {
  if (route.kind === "moveFirst") return route.move;
  if (route.kind === "mixedToPlatform") return "mixedToShielded";
  return null;
}

/** What From says of a pair this form does not send itself, or `null`. `source` is a row's label. */
export function pairNote(route: PairRoute, source: string): string | null {
  switch (route.kind) {
    case "direct":
    case "twoStep":
    case "coreToShielded":
      return null;
    case "moveFirst":
      return route.via === "shielded" ? t("pay.route.moveFirst.toShielded", { source }) : t("pay.route.moveFirst.toPlatform", { source });
    case "mixedToPlatform":
      return t("pay.route.moveFirst.mixedToPlatform");
  }
}

/** The label of the button that opens `move`. */
export function nextMoveText(move: NonNullable<ReturnType<typeof nextMove>>): string {
  if (move === "shieldedToCore" || move === "platformToCore") return t("pay.route.moveFirst.actionCore");
  return move === "mixedToShielded" || move === "coreToShielded" || move === "platformToShielded" ? t("pay.route.moveFirst.actionShielded") : t("pay.route.moveFirst.actionPlatform");
}
