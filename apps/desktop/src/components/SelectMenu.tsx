// A select drawn with Dropdown: the chosen value on a field-like trigger, its list over the content
// under it, so nothing moves. Name it with a visible label's id; the trigger is a button, so it is
// not wrapped in a <label> (a click on the list would reach the trigger again).

import { useId, useState } from "react";
import { device } from "../app/device";
import { useCompact } from "../app/layout";
import { ChoiceSheet } from "./adaptive";
import { Dropdown, DropdownChevron } from "./Dropdown";

export interface SelectOption<T> {
  value: T;
  label: string;
  testId?: string;
}

export function SelectMenu<T extends string | number>({
  value,
  options,
  onChange,
  testId,
  id,
  label,
  labelledBy,
  disabled = false,
  invalid = false,
  describedBy,
  className,
  align,
  placeholder,
}: {
  value: T;
  options: readonly SelectOption<T>[];
  onChange: (value: T) => void;
  /** On the trigger; each value is `${testId}-${value}` unless it names its own. */
  testId: string;
  /** The trigger's id, for a `<label htmlFor>` beside it. */
  id?: string;
  /** The list's accessible name. */
  label: string;
  /** The visible label's id: the trigger is named by it and the chosen value. */
  labelledBy?: string;
  disabled?: boolean;
  invalid?: boolean;
  describedBy?: string;
  className?: string;
  align?: "start" | "end";
  /** The trigger's words while no value is chosen. */
  placeholder?: string;
}) {
  const [open, setOpen] = useState(false);
  const valueId = useId();
  // With no visible label, a hidden one names the trigger, so its value is read out with it.
  const ownLabelId = useId();
  const labelIds = `${labelledBy ?? ownLabelId} ${valueId}`;
  const ownLabel = !labelledBy && (
    <span id={ownLabelId} className="sr-only">
      {label}
    </span>
  );
  const compact = useCompact();
  const chosen = options.find((o) => Object.is(o.value, value));
  const optionTestId = (o: SelectOption<T>) => o.testId ?? `${testId}-${o.value}`;
  const shown = (
    <>
      <span className="select-trigger-value" id={valueId}>{chosen?.label ?? placeholder ?? ""}</span>
      <DropdownChevron />
    </>
  );
  // A phone lists more than a few values in a sheet, as its own pickers do.
  if (compact && options.length > 5)
    return (
      <span className={className ? `select-menu ${className}` : "select-menu"}>
        {ownLabel}
        <button
          type="button"
          id={id}
          className="select-trigger"
          data-testid={testId}
          data-value={String(value)}
          aria-haspopup="dialog"
          disabled={disabled}
          aria-labelledby={labelIds}
          aria-invalid={invalid || undefined}
          aria-describedby={describedBy}
          onClick={() => {
            device.haptic("selection");
            setOpen(true);
          }}
        >
          {shown}
        </button>
        {open && (
          <ChoiceSheet
            title={label}
            choices={options.map((o) => ({ value: o.value, label: o.label, testId: optionTestId(o) }))}
            current={value}
            onPick={onChange}
            testId={`${testId}-sheet`}
            onClose={() => setOpen(false)}
          />
        )}
      </span>
    );
  return (
    <>
    {ownLabel}
    <Dropdown
      open={open}
      onOpenChange={setOpen}
      value={value}
      options={options.map((o) => ({ value: o.value, text: o.label, content: o.label, testId: optionTestId(o) }))}
      onPick={(v) => !Object.is(v, value) && onChange(v)}
      label={label}
      testId={`${testId}-menu`}
      className={className ? `select-menu ${className}` : "select-menu"}
      align={align}
      triggerProps={{
        className: "select-trigger",
        id,
        "data-testid": testId,
        "data-value": String(value),
        disabled,
        "aria-labelledby": labelIds,
        "aria-invalid": invalid || undefined,
        "aria-describedby": describedBy,
      }}
      trigger={shown}
    />
    </>
  );
}
