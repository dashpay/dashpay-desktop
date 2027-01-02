// What is in CoinJoin and the action that frees it, wherever a screen says it beside a Dash figure
// (payments/coinJoinMoney): "2.22 in CoinJoin   Return to wallet ›". The coins are freed in place, over the screen,
// which keeps what was typed: held coins by "Return to wallet", free ones by the move to the Dash wallet.

import type { ReactNode } from "react";
import type { NetworkInfo } from "../api/generated/types";
import { useBackend } from "../api/queries";
import { moveMixedFor, returnToCoreFor } from "../coinjoin/move";
import { useCoinJoinStatus } from "../coinjoin/queries";
import { COINJOIN_FREE_ACTION, coinJoinMoney } from "../payments/coinJoinMoney";
import { MoveMixedSheet } from "../screens/coinjoin/MoveMixedSheet";
import { ReturnToCoreSheet } from "../screens/coinjoin/ReturnToCoreSheet";
import { Chevron } from "./adaptive";

/** How a screen frees what is in CoinJoin: `run` starts the right flow, `sheets` are its sheets to mount once.
 * `moveInPlace`: the screen moves free coins itself (Transfer picks Mixed); `sheetsMounted`: the flows' sheets are
 * mounted already (Home's Transfer sheet carries both, wherever it is mounted). `run` is null where every coin is
 * too small to leave. */
export function useCoinJoinFree(walletId: string, network: NetworkInfo, opts: { moveInPlace?: () => void; sheetsMounted?: boolean } = {}): { run: (() => void) | null; sheets: ReactNode } {
  const b = useBackend();
  const status = useCoinJoinStatus(walletId).data;
  const returnFlow = returnToCoreFor(b, walletId);
  const moveFlow = moveMixedFor(b, walletId);
  const money = coinJoinMoney(status, true);
  const run = money && money.free + money.held === 0 ? null : () => {
    if (money && money.held > 0) returnFlow.begin();
    else if (opts.moveInPlace) opts.moveInPlace();
    else moveFlow.begin("wallet");
  };
  const sheets = opts.sheetsMounted ? null : (
    <>
      <ReturnToCoreSheet flow={returnFlow} network={network} />
      <MoveMixedSheet flow={moveFlow} network={network} />
    </>
  );
  return { run, sheets };
}

/** The row: the figure in its one name, then the action; `onFree` null, the action is off. `before`: what the screen does first (a list closes). */
export function CoinJoinFree({ text, onFree, testId, before }: { text: string; onFree: (() => void) | null; testId: string; before?: () => void }) {
  return (
    <button
      type="button"
      className="coinjoin-free"
      data-testid={testId}
      disabled={onFree === null}
      onClick={() => {
        before?.();
        onFree?.();
      }}
    >
      <span className="coinjoin-free-words">
        <span className="coinjoin-free-figure">{text}</span>
        <span className="coinjoin-free-label">{COINJOIN_FREE_ACTION.label}</span>
      </span>
      <Chevron className="coinjoin-free-chevron" />
    </button>
  );
}
