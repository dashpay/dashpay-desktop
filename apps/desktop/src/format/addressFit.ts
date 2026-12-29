import type { CSSProperties } from "react";

/** The address's length, for the style that sizes it to one line (`.address-line`). */
export const addressFit = (address: string) => ({ "--address-chars": address.length }) as CSSProperties;
