// Detail a window shows in full and a phone folds under one row: in a regular window the children
// render as they are, nothing added; in the compact layout a row labelled `label` shows or hides
// them, so a long list of facts stays one tap away instead of a screen's worth of scrolling.

import { useId, useState, type ReactNode } from "react";
import { useCompact } from "../app/layout";

export function PhoneDisclosure({ label, testId, children }: { label: string; testId?: string; children: ReactNode }) {
  const compact = useCompact();
  const [open, setOpen] = useState(false);
  const id = useId();
  if (!compact) return children;
  return (
    <>
      <button type="button" className="phone-disclosure" aria-expanded={open} aria-controls={id} data-testid={testId} onClick={() => setOpen((o) => !o)}>
        {label}
      </button>
      <div id={id} className="phone-disclosure-body" hidden={!open}>
        {children}
      </div>
    </>
  );
}
