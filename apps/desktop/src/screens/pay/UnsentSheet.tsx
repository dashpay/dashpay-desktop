import type { NetworkInfo } from "../../api/generated/types";
import { ResultSheet } from "./ResultSheet";
import type { Unsent } from "./unsent";

/** A payment whose page went before it could say it was not sent (unsent.ts). */
export function UnsentSheet({ outcome, network, onClose }: { outcome: Unsent; network: NetworkInfo; onClose: () => void }) {
  return <ResultSheet outcome={outcome} network={network} draft={null} returnFocus={() => null} retrying={false} onRetry={() => null} onDone={onClose} away />;
}
