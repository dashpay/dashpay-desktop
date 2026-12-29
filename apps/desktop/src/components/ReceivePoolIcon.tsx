import type { ReceivePool } from "../api/generated/types";
import { Glyph } from "./basics";

export function PoolIcon({ pool }: { pool: ReceivePool }) {
  if (pool === "dash") return <Glyph />;
  return (
    <svg aria-hidden="true" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round">
      {pool === "platform" ? (
        <path d="m12 3 10 5-10 5L2 8zM2 12l10 5 10-5M2 16l10 5 10-5" />
      ) : (
        <path d="M12 2 4 5v6c0 5 3 8 8 11 5-3 8-6 8-11V5zM9 12l2 2 4-5" />
      )}
    </svg>
  );
}
