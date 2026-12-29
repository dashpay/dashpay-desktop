// A phone's amounts with the unit: `text`, short (`Display.brief`), and whether it dropped digits; `whole`,
// every duff with trailing zeros trimmed (`Display.exact`), for money leaving the wallet. `null` in a window,
// which writes its amounts itself.

import { useContext, useMemo } from "react";
import { LaunchContext } from "../app/launch";
import { useCompact } from "../app/layout";
import { useUi } from "../app/ui";
import { display } from "../format/display";

export type PhoneAmount = (duffs: number) => { text: string; exact: boolean; whole: string };

export function usePhoneAmount(clear = false): PhoneAmount | null {
  const compact = useCompact();
  const network = useContext(LaunchContext)?.network ?? null;
  const unit = useUi((s) => s.prefs.unit);
  const decimalDigits = useUi((s) => s.prefs.decimalDigits);
  const discreet = useUi((s) => s.discreet);
  return useMemo(() => {
    if (!compact || !network) return null;
    const shown = display({ unit, decimalDigits }, network);
    return (duffs: number) => {
      if (discreet && !clear) return { text: shown.masked(), exact: true, whole: shown.masked() };
      const short = shown.brief(duffs);
      const whole = shown.exact(duffs);
      return { text: `${short} ${shown.name}`, exact: short === whole, whole: `${whole} ${shown.name}` };
    };
  }, [compact, network, unit, decimalDigits, discreet, clear]);
}
