// A list's detail pane, adaptive: in a window it sits beside its list as it always did (showing the
// first row before any is chosen); in the compact layout the list fills the screen and the pane of a
// row the user chose opens over it as a sheet, which back closes. Nothing opens on a phone until a row
// is chosen.

import type { ReactNode } from "react";
import { useCompact } from "../app/layout";
import { Sheet } from "./sheet";

export function DetailPane({ chosen, title, testId, onClose, children }: { chosen: boolean; title: ReactNode; testId: string; onClose: () => void; children: ReactNode }) {
  const compact = useCompact();
  if (!compact) return children;
  if (!chosen) return null;
  return (
    <Sheet title={title} width="large" testId={testId} onClose={onClose}>
      <div className="detail-pane-sheet">{children}</div>
    </Sheet>
  );
}
