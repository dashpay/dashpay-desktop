// A payment straight from Shielded with its fee taken out of the amount ("Subtract fee"): the engine's quotes put the
// fee on top, so the amount is quoted again less it until no more leaves than was asked.

import { isAppError } from "../api/backend";
import { CREDITS_PER_DUFF, SHIELDED_CODES } from "../api/pending";

/** The fee grows with the notes an amount takes, which taking the fee out only makes fewer. */
const ROUNDS = 5;

const up = (credits: bigint): number => Number((credits + CREDITS_PER_DUFF - 1n) / CREDITS_PER_DUFF);

/** `quote` of the most that leaves `asked` duffs in all, or less by what a duff can't hold. `leaves`: what a quote
 * takes out of the balance, in credits. Rejects as `quote` does. */
export async function quoteLessFee<Q>(asked: number, quote: (duffs: number) => Promise<Q>, leaves: (q: Q) => bigint): Promise<Q> {
  let amount = asked;
  for (let round = 1; ; round++) {
    let over: number;
    try {
      const q = await quote(amount);
      over = up(leaves(q)) - asked;
      if (over <= 0) return q;
    } catch (e) {
      // All the balance holds: the refusal says how much its fee lacks.
      if (!isAppError(e) || e.code !== SHIELDED_CODES.insufficientFunds || e.data?.kind !== "credits") throw e;
      over = up(BigInt(e.data.needed) - BigInt(e.data.available));
      if (over <= 0 || over >= amount || round === ROUNDS) throw e;
    }
    if (round === ROUNDS || over >= amount) throw new Error("the fee takes all of the amount");
    amount -= over;
  }
}
