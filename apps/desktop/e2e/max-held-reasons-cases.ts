export const MAX_HELD_REASONS = [
  ["user", "transfer-max-held-user", "Max can't run: some coins in your Dash wallet are locked. Unlock them in Coin selection, then try Max again."],
  ["dust", "transfer-max-held-dust", "Max can't run: some small coins are kept locked for protection. Unlock them in Coin selection, then try Max again."],
  ["reserved", "transfer-max-held-reserved", "Max can't run: some Dash is held by something still in progress. Try Max again once it finishes."],
  ["denomination", "transfer-max-held-denomination", "Max can't run: your Dash wallet holds mixed coins, which Max keeps apart. Enter an amount instead."],
  ["unavailable", "transfer-max-held-unavailable", "Max can't run: some Dash in your wallet is unavailable to this transfer. Enter an amount instead."],
] as const;
