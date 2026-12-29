import { t } from "../i18n";

/** `part` of `whole` in `fmt`'s form, the unit said once ("14.80 of 17.04 DASH"). */
export function ofBalance(fmt: (duffs: number) => string, part: number, whole: number): string {
  const a = fmt(part);
  const b = fmt(whole);
  const space = b.lastIndexOf(" ");
  const unit = space > 0 ? b.slice(space) : "";
  return t("transfer.ofBalance", { amount: unit && a.endsWith(unit) ? a.slice(0, -unit.length) : a, balance: b });
}
