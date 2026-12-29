import { useId, type ButtonHTMLAttributes, type Ref } from "react";
import { useArmed } from "./arm";

// The styles and sizes the gate screens use; the rest of DashUIKit's catalogue comes with the screens that need it.
export type ButtonStyle = "plainBlue" | "plainRed" | "filledWhiteBlue" | "filledBlue" | "tintedBlue" | "tintedGray" | "tintedWhite";
export type ButtonSize = "large" | "medium" | "small";

export function DashButton({
  variant,
  size = "medium",
  fill = false,
  className,
  children,
  why,
  whyId,
  arm = false,
  armKey,
  busy = false,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & {
  variant: ButtonStyle;
  size?: ButtonSize;
  fill?: boolean;
  ref?: Ref<HTMLButtonElement>;
  /** Why the button is disabled (DEC-1058): shown as a line beside it, described to a screen reader
   * and in the tooltip. Nothing shows while it is enabled. */
  why?: string | null;
  /** The id of a visible line the screen already shows for the reason (a card that explains several
   * buttons at once): the button is described by it, and no line of its own is added. */
  whyId?: string;
  /** A review's confirming action (QT-059): it takes no press for `ARM_MS` after it appears, or
   * after its `data-testid` changes, while looking ready (`data-arming` marks the moment). */
  arm?: boolean;
  /** What else arms it again when it changes, such as the figures a review shows arriving. */
  armKey?: unknown;
  /** Busy with what it started (Sending…): its box and place stay, a spinner before its label. Pass
   * `disabled` too: a busy button takes no press. */
  busy?: boolean;
}) {
  const ownId = useId();
  const arming = !useArmed(arm, armKey ?? rest["data-testid" as keyof typeof rest]);
  const reason = rest.disabled ? why : null;
  const ownLine = !!reason && !whyId;
  const describedBy = reason ? (whyId ?? ownId) : rest["aria-describedby"];
  return (
    <>
      <button
        type="button"
        {...rest}
        title={reason || rest.title}
        aria-describedby={describedBy}
        aria-disabled={arming || rest["aria-disabled"]}
        aria-busy={busy ? true : rest["aria-busy"]}
        data-busy={busy ? "" : undefined}
        data-arming={arming ? "" : rest["data-arming" as keyof typeof rest]}
        // A press while it arms does nothing, a form's submit included.
        onClick={arming ? (e) => e.preventDefault() : rest.onClick}
        className={`dash-button dash-button-${variant} dash-button-${size} ${fill ? "dash-button-fill" : ""} ${className ?? ""}`}
      >
        {busy && <span className="spinner dash-button-spinner" aria-hidden="true" />}
        {children}
      </button>
      {ownLine && (
        <span id={ownId} className="dash-button-why">
          {reason}
        </span>
      )}
    </>
  );
}

/** `label`, in a slot as wide as the wider of it and `other`, so switching between them moves nothing. */
export function SlotLabel({ label, other }: { label: string; other: string }) {
  return (
    <span className="dash-button-slot" data-other={other}>
      <span>{label}</span>
    </span>
  );
}
