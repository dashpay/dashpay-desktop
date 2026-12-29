// The one search field on a phone (styles/compact-list.css `ph-search`): the glass at its start,
// and once something is typed a clear button of a tap's size at its end, which gives focus back to
// the field. In a window the same input, with the browser's own clear.

import { useRef, type ComponentProps } from "react";
import { useCompact } from "../app/layout";
import { useT } from "../i18n";
import { VectorIcon } from "./icons/vector";

export function SearchField({
  value,
  onChange,
  label,
  testId,
  className,
  ref,
  ...input
}: Omit<ComponentProps<"input">, "value" | "onChange" | "type"> & {
  value: string;
  onChange: (value: string) => void;
  /** Its accessible name; also the placeholder unless one is given. */
  label: string;
  testId: string;
}) {
  const t = useT();
  const compact = useCompact();
  const field = useRef<HTMLInputElement>(null);
  return (
    <div className="ph-search">
      {compact && <VectorIcon name="search" size={18} className="ph-search-icon" />}
      <input
        ref={(el) => {
          field.current = el;
          if (typeof ref === "function") ref(el);
          else if (ref) ref.current = el;
        }}
        type="search"
        enterKeyHint="search"
        autoComplete="off"
        autoCorrect="off"
        autoCapitalize="off"
        spellCheck={false}
        placeholder={label}
        aria-label={label}
        {...input}
        className={className ? `ph-search-field ${className}` : "ph-search-field"}
        data-testid={testId}
        value={value}
        onChange={(e) => onChange(e.target.value)}
      />
      {compact && value !== "" && (
        <button
          type="button"
          className="ph-search-clear"
          data-testid={`${testId}-clear`}
          aria-label={t("components.empty.action.clearSearch")}
          onClick={() => {
            onChange("");
            field.current?.focus();
          }}
        >
          <span className="ph-search-clear-mark" aria-hidden="true">
            <VectorIcon name="close" size={12} />
          </span>
        </button>
      )}
    </div>
  );
}
