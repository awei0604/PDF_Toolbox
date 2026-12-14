import { useEffect, useRef } from "react";
import { useAppStore } from "../store/useAppStore";
import { usePageManageStore } from "../store/usePageManageStore";

export default function UnsavedChangesModal() {
  const open = usePageManageStore((s) => s.discardModalOpen);
  const resolveDiscardConfirmation = usePageManageStore(
    (s) => s.resolveDiscardConfirmation,
  );
  const continueBtnRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (!open) return;

    continueBtnRef.current?.focus();

    function handleKeyDown(e: KeyboardEvent) {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        resolveDiscardConfirmation(false);
      }
    }

    window.addEventListener("keydown", handleKeyDown, true);
    return () => window.removeEventListener("keydown", handleKeyDown, true);
  }, [open, resolveDiscardConfirmation]);

  if (!open) return null;

  function handleContinueEditing() {
    if (useAppStore.getState().page !== "pages") {
      useAppStore.getState().setPage("pages");
    }
    resolveDiscardConfirmation(false);
  }

  return (
    <div
      className="modal-backdrop"
      onClick={handleContinueEditing}
      role="presentation"
    >
      <div
        className="modal-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="unsaved-modal-title"
        aria-describedby="unsaved-modal-desc"
        onClick={(e) => e.stopPropagation()}
      >
        <h2 id="unsaved-modal-title" className="modal-title">
          尚未儲存變更
        </h2>
        <p id="unsaved-modal-desc" className="modal-body">
          您目前的修改尚未儲存，如果現在離開，所有的變更將會遺失。請問您要如何處理？
        </p>
        <div className="modal-actions">
          <button
            type="button"
            className="btn btn-danger-solid"
            onClick={() => resolveDiscardConfirmation(true)}
          >
            捨棄變更
          </button>
          <button
            ref={continueBtnRef}
            type="button"
            className="btn"
            onClick={handleContinueEditing}
          >
            繼續編輯
          </button>
        </div>
      </div>
    </div>
  );
}
