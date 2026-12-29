// A small round icon button (a phone's clear ✕, close, more): the disc drawn small, the press a full
// 44 pt, the name for a screen reader only. `icon` is an SVG drawn in the current colour.

import type { ButtonHTMLAttributes, ReactNode } from "react";

export function RoundIconButton({ label, icon, className, ...rest }: { label: string; icon: ReactNode } & Omit<ButtonHTMLAttributes<HTMLButtonElement>, "children" | "aria-label">) {
  return (
    <button type="button" {...rest} className={className ? `round-icon-button ${className}` : "round-icon-button"} aria-label={label}>
      <span className="round-icon-button-disc" aria-hidden="true">
        {icon}
      </span>
    </button>
  );
}

/** The ✕ of a clear or close button. */
export function CrossIcon() {
  return (
    <svg viewBox="0 0 12 12" aria-hidden="true">
      <path d="m2.5 2.5 7 7m0-7-7 7" />
    </svg>
  );
}
