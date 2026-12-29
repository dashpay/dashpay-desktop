// Detail lists (UX-SPEC C11 DetailList): a label and its value, and a value with a copy button.

import { useId, useState, type ReactNode } from "react";
import { useCompact } from "../app/layout";
import { useT } from "../i18n";
import { AddressLine } from "./AddressLine";
import { CopyIconButton } from "./copy";

export function DetailRow({ label, children, testId, className }: { label: string; children: ReactNode; testId?: string; className?: string }) {
  return (
    <div className={className ? `detail-row ${className}` : "detail-row"} data-testid={testId}>
      <dt className="detail-label">{label}</dt>
      <dd className="detail-value">{children}</dd>
    </div>
  );
}

/** `value` as its first `head` and last `head - 1` characters around an ellipsis, when longer than
 * twice `head`. */
export function middleTruncate(value: string, head = 8): string {
  return value.length > 2 * head ? `${value.slice(0, head)}…${value.slice(1 - head)}` : value;
}

/** A long value shortened in its middle. On a phone, where no tooltip shows the rest, a tap
 * shows the whole value (wrapped) and another shortens it again. */
export function Identifier({ value, mono = false, suffix }: { value: string; mono?: boolean; suffix?: string }) {
  const compact = useCompact();
  const [whole, setWhole] = useState(false);
  const shown = middleTruncate(value, compact ? 7 : 8);
  const full = suffix ? `${value}${suffix}` : value;
  const visible = suffix ? `${shown}${suffix}` : shown;
  if (shown === value) {
    return (
      <bdi className={mono ? "identifier mono" : "identifier"} title={full}>
        {full}
      </bdi>
    );
  }
  if (compact) {
    return (
      <button type="button" className={mono ? "identifier identifier-reveal mono" : "identifier identifier-reveal"} aria-expanded={whole} onClick={() => setWhole((w) => !w)}>
        <bdi dir="ltr" aria-hidden={!whole || undefined}>
          {whole ? full : visible}
        </bdi>
        {!whole && <span className="sr-only">{full}</span>}
      </button>
    );
  }
  return (
    <bdi className={mono ? "identifier mono" : "identifier"} title={full}>
      <span aria-hidden="true">{visible}</span>
      <span className="sr-only">{full}</span>
    </bdi>
  );
}

/** `value` with a copy button; `display` is shown in its place when given (a shortened id), and
 * `line` keeps it to one line with its middle elided (an address, a link: AddressLine). The
 * button's name is `action`, a whole sentence ("Copy data directory"), else the catalog's copy
 * sentence around the noun `label`. `line`: on a phone the value is one line, whole when it fits and
 * elided in its middle when not (AddressLine); a window shows it whole. A `truncate` value keeps its
 * tap-to-reveal identifier in a window and is one line on a phone. */
/** `describe`: one of several alike copy buttons on screen, described by the value it copies, after `describedBy`'s. */
export function CopyValue({ value, label, action, mono = false, display, truncate = false, line = false, suffix, ltr = false, secret = false, describe = false, describedBy }: { value: string; mono?: boolean; display?: string; truncate?: boolean; line?: boolean; suffix?: string; ltr?: boolean; secret?: boolean; describe?: boolean; describedBy?: string } & ({ label: string; action?: undefined } | { label?: undefined; action: string })) {
  const t = useT();
  const compact = useCompact();
  const copied = suffix ? `${value}${suffix}` : value;
  const shown = display ?? copied;
  // A phone shows every long value one way: one line, its middle elided (AddressLine).
  const asLine = compact && (line || truncate);
  const valueId = useId();
  const description = describe ? [describedBy, valueId].filter(Boolean).join(" ") : undefined;
  return (
    <span className={asLine ? "copy-value copy-value-line" : "copy-value"}>
      {asLine ? <AddressLine address={truncate ? copied : shown} mono={mono} /> : truncate ? <Identifier value={value} mono={mono} suffix={suffix} /> : <span className={mono ? "mono" : undefined}>{ltr ? <bdi dir="ltr">{shown}</bdi> : shown}</span>}
      {describe && (
        <span id={valueId} hidden>
          {copied}
        </span>
      )}
      <CopyIconButton text={copied} label={action ?? t("components.copy.value", { label: label! })} secret={secret} describedBy={description} />
    </span>
  );
}
