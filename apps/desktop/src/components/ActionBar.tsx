// A page's primary action row (the adaptive action bar): in a window it is the row of buttons where
// the page puts it; in the compact layout it pins above the tab bar (or the home indicator), full
// width, so the one thing to do next stays under the thumb however far the page scrolls. It adds a
// class and nothing else, so a regular window draws the row exactly as its own class says.

import type { ReactNode } from "react";

export function ActionBar({ className, children, ...rest }: { className?: string; children: ReactNode; "data-gives-way"?: boolean }) {
  return <div className={className ? `${className} action-bar` : "action-bar"} {...rest}>{children}</div>;
}
