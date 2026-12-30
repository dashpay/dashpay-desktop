import { useState } from "react";
import { useUi } from "./ui";

export type LiveError = string | { read: (discreet: boolean) => string } | null;

export function useLiveError() {
  const discreet = useUi((s) => s.discreet);
  const [error, setError] = useState<LiveError>(null);
  return [error && typeof error !== "string" ? error.read(discreet) : error, setError] as const;
}
