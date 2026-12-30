export const MAX_HELD_REASONS = [
  ["user", "transfer-max-held-user", "Max can't run: some coins in your Dash wallet are locked. Unlock them in Coin selection, then try Max again."],
  ["dust", "transfer-max-held-dust", "Max can't run: some small coins are kept locked for protection. Unlock them in Coin selection, then try Max again."],
  ["masternode", "transfer-max-held-masternode", "Max can't run: this wallet also holds Dash for a masternode, which Max can't move."],
  ["reserved", "transfer-max-held-reserved", "Max can't run: some Dash is held by something unfinished. Finish it or wait, then try Max again."],
  ["denomination", "transfer-max-held-denomination", "Max can't run: your Dash wallet holds mixed coins, which Max keeps apart. Enter an amount instead."],
  ["unavailable", "transfer-max-held-unavailable", "Max can't run: some Dash in your wallet is unavailable to this transfer. Enter an amount instead."],
] as const;
