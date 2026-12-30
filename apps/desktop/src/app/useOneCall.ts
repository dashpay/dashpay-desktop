// A sheet's calls, one at a time: what one answers shows as the sheet stops being busy, in one render, so the next
// step's controls can take focus, and nothing shows once the sheet is gone.

import { useRef, useState } from "react";
import { useStillOpen } from "./stillOpen";

/** What went wrong, worded as it is shown: a change of language changes it too. */
export type Problem = { text: () => string } | null;

export function useOneCall() {
  const open = useStillOpen();
  const running = useRef(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Problem>(null);
  /** `act` answers what shows its result; `say` words its failure. */
  const run = async (act: () => Promise<() => void>, say: (e: unknown) => () => string) => {
    if (running.current) return;
    running.current = true;
    setBusy(true);
    setProblem(null);
    const show = await act().catch((e: unknown) => {
      const text = say(e);
      return () => setProblem({ text });
    });
    running.current = false;
    if (!open.current) return;
    show();
    setBusy(false);
  };
  return { open, busy, problem, setProblem, run };
}
