// The display settings' save, apart from the General tab so the screens that use it (Updates,
// Security) do not load General and what it shows (app/lazyScreens.ts).

import { useMemo, useState } from "react";
import type { UiSettings } from "../../api/generated/types";
import { useBackend } from "../../api/queries";
import { useLaunch } from "../../app/App";
import { useUi } from "../../app/ui";
import { OptionsText } from "../../settings/options";
import { savePrefs, settledPending } from "../../settings/prefs";

/** The display settings as the controls show them, and their save; the problem says when dw-app
 * could not write them. A change shows at once, while its save is out (D36). */
export function useSavePrefs() {
  const backend = useBackend();
  const launch = useLaunch();
  const saved = useUi((s) => s.prefs);
  const [pending, setPending] = useState<Partial<UiSettings>>({});
  const [problem, setProblem] = useState<string | null>(null);
  /** Resolves to whether dw-app wrote the change; a failure shows `problem`. */
  const save = (patch: Partial<UiSettings>) => {
    setPending((p) => ({ ...p, ...patch }));
    return savePrefs(backend, launch, patch)
      .then(
        () => {
          setProblem(null);
          return true;
        },
        () => {
          setProblem(OptionsText.settingsNotSaved);
          return false;
        },
      )
      .finally(() => setPending((p) => settledPending(p, patch)));
  };
  const prefs = useMemo(() => ({ ...saved, ...pending }), [saved, pending]);
  return { prefs, save, problem };
}
