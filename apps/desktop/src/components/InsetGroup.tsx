// A phone's grouped list: its rows on one card, a hairline between them, as the OS settings lists draw
// them. Rows keep their own content and press state; the group gives them the card. A window draws the
// children as before, with no wrapper.
//
//   <InsetGroup testId="receive-rows"><FoldOnPhone …/><button className="fold-row" …/></InsetGroup>

import type { ReactNode } from "react";
import { useCompact } from "../app/layout";

export function InsetGroup({ children, className, testId }: { children: ReactNode; className?: string; testId?: string }) {
  if (!useCompact()) return <>{children}</>;
  return (
    <div className={className ? `inset-group ${className}` : "inset-group"} data-testid={testId}>
      {children}
    </div>
  );
}
