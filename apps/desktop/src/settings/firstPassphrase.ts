// What came of a wallet's first passphrase, for its sheet (Settings ▸ Security). The page can go while the engine works
// on it, or while the sheet says how it failed: the sheet opens again with that once the page is back. That nobody can
// tell whether the passphrase is in force stays true until the app restarts, so the sheet says it each time it is opened.

import { useEffect, useState } from "react";
import type { EncryptModel } from "./security";

let kept: EncryptModel | null = null;

/** Whether the sheet opens by itself: the page went before the person had closed it, and the wallet has no passphrase
 * yet (`encrypted`). Once it has one, the unlock has shown which. */
export const firstPassphrasePending = (encrypted: boolean): boolean => !encrypted && kept !== null && kept.step !== "done" && !kept.read;

/** The wallet is gone, and what its first passphrase came to with it. */
export function forgetFirstPassphrase() {
  kept = null;
}

export function useFirstPassphrase(make: () => EncryptModel): EncryptModel {
  const [model] = useState(() => (kept !== null && kept.step !== "done" ? kept : make()));
  useEffect(() => {
    kept = null;
    return () => {
      if (model.step === "working" || model.step === "unclear" || (model.asked && model.error !== null && !model.read)) kept = model;
    };
  }, [model]);
  return model;
}
