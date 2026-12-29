// The pieces every Settings tab is built of: a titled card and a row's hint.

import { useId, useState, type ReactNode } from "react";
import { failureText } from "../../onboarding/model";

export function SettingsCard({ title, testId, children }: { title: string; testId: string; children: ReactNode }) {
  const id = useId();
  return (
    <section className="card-l1 settings-card" aria-labelledby={id} data-testid={testId}>
      <h2 id={id} className="settings-card-title">
        {title}
      </h2>
      {children}
    </section>
  );
}

/** Whether backups stay, as an open sheet says it: `null` is not known. A sheet that once said so
 * goes on until it knows that some stay, so its line never goes away under a finger. */
export function useBackupsStay(known: boolean | null): boolean | null {
  const [unsure, setUnsure] = useState(known === null);
  if (known === null && !unsure) setUnsure(true);
  return known || (unsure ? null : false);
}

/** What a detail row shows while its query has no data: the failure, or an ellipsis. */
export function pendingText(q: { isError: boolean; error: unknown }): string {
  return q.isError ? failureText(q.error) : "…";
}

export function Hint({ children, id, testId }: { children: ReactNode; id?: string; testId?: string }) {
  return (
    <p className="field-hint settings-hint" id={id} data-testid={testId}>
      {children}
    </p>
  );
}

export function Problem({ text, testId }: { text: string | null; testId: string }) {
  if (!text) return null;
  return (
    <p className="form-problem" role="alert" data-testid={testId}>
      {text}
    </p>
  );
}

export function Done({ text, testId }: { text: string | null; testId: string }) {
  if (!text) return null;
  return (
    <p className="settings-done" role="status" data-testid={testId}>
      {text}
    </p>
  );
}
