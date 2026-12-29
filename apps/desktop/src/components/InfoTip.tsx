// An ⓘ that opens a short sheet: where a phone keeps the one plain sentence on screen and puts the
// mechanics, or the exact numbers, one tap away. A press beside an amount field keeps its keypad.

import { useState, type ReactNode } from "react";
import { useKeepsKeypad } from "./AmountInput";
import { Sheet } from "./sheet";

export function InfoTip({ label, title, testId, children }: { label: string; title: string; testId: string; children: ReactNode }) {
  const keepsKeypad = useKeepsKeypad();
  const [open, setOpen] = useState(false);
  return (
    <>
      <button {...keepsKeypad} type="button" className="info-sheet-tip" data-testid={testId} aria-label={label} aria-haspopup="dialog" onClick={() => setOpen(true)}>
        <svg viewBox="0 0 20 20" width="20" height="20" aria-hidden="true">
          <circle cx="10" cy="10" r="7.5" />
          <path d="M10 9v5M10 6.5v.5" />
        </svg>
      </button>
      {open && (
        <Sheet title={title} width="small" testId={`${testId}-sheet`} onClose={() => setOpen(false)}>
          {children}
        </Sheet>
      )}
    </>
  );
}
