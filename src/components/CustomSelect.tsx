import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";

export interface CustomSelectOption {
  value: string;
  label: string;
}

interface CustomSelectProps {
  value: string;
  options: CustomSelectOption[];
  disabled?: boolean;
  dirty?: boolean;
  hasError?: boolean;
  ariaLabel?: string;
  /** Compact variant used inside compound controls such as the date row. */
  compact?: boolean;
  onChange: (value: string) => void;
}

const SELECT_OPEN_EVENT = "pdftoolbox:custom-select-open";

export default function CustomSelect({
  value,
  options,
  disabled = false,
  dirty = false,
  hasError = false,
  ariaLabel,
  compact = false,
  onChange,
}: CustomSelectProps) {
  const instanceId = useId();
  const rootRef = useRef<HTMLDivElement | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);

  const [open, setOpen] = useState(false);
  const [openUpward, setOpenUpward] = useState(false);

  const selected = options.find((o) => o.value === value) ?? options[0];
  const displayLabel = selected?.label ?? "";

  // Close when another CustomSelect opens.
  useEffect(() => {
    function handleOtherOpen(e: Event) {
      const detail = (e as CustomEvent<string>).detail;
      if (detail !== instanceId) {
        setOpen(false);
      }
    }
    window.addEventListener(SELECT_OPEN_EVENT, handleOtherOpen);
    return () => window.removeEventListener(SELECT_OPEN_EVENT, handleOtherOpen);
  }, [instanceId]);

  // Close on outside click or Escape key.
  useEffect(() => {
    if (!open) return;

    function handlePointerDown(e: PointerEvent) {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    }

    function handleKeyDown(e: KeyboardEvent) {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        setOpen(false);
        triggerRef.current?.focus();
      }
    }

    window.addEventListener("pointerdown", handlePointerDown, true);
    window.addEventListener("keydown", handleKeyDown, true);
    return () => {
      window.removeEventListener("pointerdown", handlePointerDown, true);
      window.removeEventListener("keydown", handleKeyDown, true);
    };
  }, [open]);

  // Detect whether there is enough room below; flip upward if near the bottom edge.
  useLayoutEffect(() => {
    if (!open || !triggerRef.current) return;
    const rect = triggerRef.current.getBoundingClientRect();
    const menuHeight = menuRef.current?.offsetHeight ?? Math.min(options.length * 36 + 10, 240);
    const workspace = triggerRef.current.closest(".workspace");
    const containerBottom = workspace
      ? Math.min(window.innerHeight, workspace.getBoundingClientRect().bottom)
      : window.innerHeight;
    const containerTop = workspace
      ? Math.max(0, workspace.getBoundingClientRect().top)
      : 0;

    const spaceBelow = containerBottom - rect.bottom;
    const spaceAbove = rect.top - containerTop;
    setOpenUpward(spaceBelow < menuHeight + 12 && spaceAbove > spaceBelow);
  }, [open, options.length]);

  function toggleOpen() {
    if (disabled) return;
    setOpen((prev) => {
      const next = !prev;
      if (next) {
        window.dispatchEvent(new CustomEvent(SELECT_OPEN_EVENT, { detail: instanceId }));
      }
      return next;
    });
  }

  return (
    <div
      ref={rootRef}
      className={`custom-select${compact ? " custom-select-compact" : ""}${open ? " is-open" : ""}`}
    >
      <button
        ref={triggerRef}
        type="button"
        role="combobox"
        aria-expanded={open}
        aria-haspopup="listbox"
        aria-label={ariaLabel}
        disabled={disabled}
        title={displayLabel}
        className={`custom-select-trigger${dirty ? " is-dirty" : ""}${hasError ? " has-error" : ""}`}
        onClick={toggleOpen}
      >
        <span className="custom-select-label">{displayLabel}</span>
        <span className="custom-select-caret" aria-hidden="true">
          ▾
        </span>
      </button>

      {open && (
        <div
          ref={menuRef}
          role="listbox"
          aria-label={ariaLabel}
          className={`custom-select-menu${openUpward ? " custom-select-menu-up" : ""}`}
        >
          {options.map((opt) => {
            const active = opt.value === value;
            return (
              <button
                key={opt.value}
                type="button"
                role="option"
                aria-selected={active}
                title={opt.label}
                className={`custom-select-option${active ? " is-selected" : ""}`}
                onClick={() => {
                  onChange(opt.value);
                  setOpen(false);
                  triggerRef.current?.focus();
                }}
              >
                <span className="custom-select-option-text">{opt.label}</span>
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
