import { t } from "../i18n";

/** A payment in the PIN step's words: "Send 0.25 DASH" and "to …". */
export const sendWords = (amount: string, who: string) => ({ head: t("components.pinStep.action.send", { amount }), tail: t("components.pinStep.tail.send", { who }) });
