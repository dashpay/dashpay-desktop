export const MAX_HELD_REASONS = [
  ["denomination", "transfer-max-held-denomination", "Max can't run: your Dash wallet holds mixed coins, which Max keeps apart. Enter an amount instead."],
  ["unavailable", "transfer-max-held-unavailable", "Max can't run: some Dash in your wallet is unavailable to this transfer. Enter an amount instead."],
] as const;

const HELD = "0.100001 tDASH stays in your Dash wallet because it's locked or held.";
/** What Max leaves in the Dash wallet, as the review says it. */
export const MAX_LEAVES = [
  ["user", "transfer-max-held-user", [`${HELD} You can unlock coins in Coin selection.`]],
  ["masternode", "transfer-max-held-masternode", [HELD]],
  ["reserved", "transfer-max-held-reserved", [HELD]],
  ["dust", "transfer-max-held-dust", []],
] as const;
