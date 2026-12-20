import React, { useEffect, useRef, useState } from "react";

interface ScrubNumberInputProps {
  label: string;
  value: number;
  min?: number;
  max?: number;
  step?: number;
  precision?: number;
  unit?: string;
  disabled?: boolean;
  title?: string;
  onChange: (value: number) => void;
}

/**
 * Compact numeric control modeled after professional design tools:
 * - Hover shows horizontal resize cursor (`ew-resize`).
 * - Press and drag left/right to continuously decrease/increase value (Shift = fine step).
 * - Double-click to enter direct text editing mode (Enter commits, Esc cancels).
 * - Zero native browser spinner arrows.
 */
export default function ScrubNumberInput({
  label,
  value,
  min,
  max,
  step = 0.5,
  precision = 1,
  unit = "",
  disabled = false,
  title,
  onChange,
}: ScrubNumberInputProps) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState("");
  const [scrubbing, setScrubbing] = useState(false);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const dragRef = useRef<{
    startX: number;
    startValue: number;
    moved: boolean;
  } | null>(null);

  function clampAndRound(raw: number): number {
    let v = raw;
    if (typeof min === "number") v = Math.max(min, v);
    if (typeof max === "number") v = Math.min(max, v);
    const factor = Math.pow(10, precision);
    return Math.round(v * factor) / factor;
  }

  function formatDisplay(v: number): string {
    if (!Number.isFinite(v)) return "0";
    const rounded = clampAndRound(v);
    if (precision <= 0) return String(Math.round(rounded));
    return Number.isInteger(rounded) ? String(rounded) : rounded.toFixed(precision);
  }

  useEffect(() => {
    if (editing && inputRef.current) {
      inputRef.current.focus();
      inputRef.current.select();
    }
  }, [editing]);

  useEffect(() => {
    if (!scrubbing) return;

    function onPointerMove(e: PointerEvent) {
      const state = dragRef.current;
      if (!state) return;
      const dx = e.clientX - state.startX;
      if (!state.moved && Math.abs(dx) < 3) return;
      state.moved = true;
      const multiplier = e.shiftKey ? 0.2 : 1;
      const next = clampAndRound(state.startValue + dx * step * multiplier);
      onChange(next);
    }

    function onPointerUp() {
      dragRef.current = null;
      setScrubbing(false);
    }

    window.addEventListener("pointermove", onPointerMove);
    window.addEventListener("pointerup", onPointerUp);
    return () => {
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
    };
  }, [scrubbing, step, min, max, precision, onChange]);

  function commitEdit() {
    const trimmed = draft.trim();
    const parsed = Number(trimmed);
    if (trimmed !== "" && Number.isFinite(parsed)) {
      onChange(clampAndRound(parsed));
    }
    setEditing(false);
  }

  function handlePointerDown(e: React.PointerEvent<HTMLSpanElement>) {
    if (disabled || editing || e.button !== 0) return;
    // Let double-click cleanly enter text editing without fighting a click-drag.
    if (e.detail >= 2) return;
    e.preventDefault();
    dragRef.current = {
      startX: e.clientX,
      startValue: value,
      moved: false,
    };
    setScrubbing(true);
  }

  function handleDoubleClick(e: React.MouseEvent<HTMLSpanElement>) {
    if (disabled) return;
    e.preventDefault();
    e.stopPropagation();
    dragRef.current = null;
    setScrubbing(false);
    setDraft(formatDisplay(value));
    setEditing(true);
  }

  const tooltip =
    title ?? `${label}：按住左右拖曳調整（按住 Shift 微調），雙擊直接輸入`;

  return (
    <span
      className={`scrub-num ${scrubbing ? "is-scrubbing" : ""} ${editing ? "is-editing" : ""} ${
        disabled ? "is-disabled" : ""
      }`}
      title={tooltip}
    >
      <span
        className="scrub-num-label"
        onPointerDown={handlePointerDown}
        onDoubleClick={handleDoubleClick}
      >
        {label}
      </span>
      {editing ? (
        <input
          ref={inputRef}
          type="text"
          inputMode="decimal"
          className="scrub-num-input"
          aria-label={label}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={commitEdit}
          onKeyDown={(e) => {
            e.stopPropagation();
            if (e.key === "Enter") {
              e.preventDefault();
              commitEdit();
            } else if (e.key === "Escape") {
              e.preventDefault();
              setEditing(false);
            }
          }}
        />
      ) : (
        <span
          className="scrub-num-value"
          role="spinbutton"
          tabIndex={disabled ? -1 : 0}
          aria-label={label}
          aria-valuenow={clampAndRound(value)}
          aria-valuemin={min}
          aria-valuemax={max}
          onPointerDown={handlePointerDown}
          onDoubleClick={handleDoubleClick}
          onKeyDown={(e) => {
            if (disabled) return;
            if (e.key === "Enter") {
              e.preventDefault();
              setDraft(formatDisplay(value));
              setEditing(true);
            } else if (e.key === "ArrowRight" || e.key === "ArrowUp") {
              e.preventDefault();
              onChange(clampAndRound(value + (e.shiftKey ? step * 10 : step)));
            } else if (e.key === "ArrowLeft" || e.key === "ArrowDown") {
              e.preventDefault();
              onChange(clampAndRound(value - (e.shiftKey ? step * 10 : step)));
            }
          }}
        >
          {formatDisplay(value)}
          {unit}
        </span>
      )}
    </span>
  );
}
