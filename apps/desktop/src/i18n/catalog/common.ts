import type { Tree } from "../core";

export const common = {
  pendingAmount: "{amount} pending",
  fundsConfirming: "{amount} is still confirming. Try again in a few minutes.",
  noSpendable: "No spendable Dash is available.",
  cancel: "Cancel",
  /** A phone's row that opens what a screen keeps out of its default view (an ID, dates). */
  details: "Details",
  save: "Save",
  /** A page still loading its code: said to screen readers only (components/PageSkeleton.tsx). */
  loading: "Loading…",
  /** The ⓘ beside a sentence that opens who sees what (InfoTip): its label and its sheet's title. */
  privacy: "Privacy",
  /** "a, b and c": the last two items of a list. */
  listLast: "{rest} and {last}",
  listSeparator: ", ",
  /** An amount field holds text that is no amount; `example` is a number in the unit, as typed. */
  invalidAmount: "Enter an amount in {unit}, for example {example}.",
  /** A read the engine ended without an answer (`platform.timeout`): the sheet stays open to try again. */
  tookTooLong: "That took too long. Try again.",
  /** A label and what it says, side by side: "Refused: too late". The colon and its spaces are the language's own. */
  labelled: "{label}: {value}",
} as const satisfies Tree;
