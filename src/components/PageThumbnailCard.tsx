import { useEffect, useRef, useState } from "react";
import type { RenderTask } from "pdfjs-dist";
import type { ManagedPageItem } from "../types";
import { acquirePdfDocument, scheduleThumbnailRender } from "../utils/pdfDocCache";
import {
  IconArrowDown,
  IconArrowUp,
  IconCopy,
  IconRotateRight,
  IconTrash,
} from "./EditorIcons";

interface PageThumbnailCardProps {
  item: ManagedPageItem;
  index: number;
  totalCount: number;
  docSizeBytes: number;
  selected: boolean;
  disabled: boolean;
  isDragTarget: boolean;
  onSelect: () => void;
  onMoveLeft: () => void;
  onMoveRight: () => void;
  onRotateRight: () => void;
  onDuplicate: () => void;
  onDelete: () => void;
  onDragStart: () => void;
  onDragEnter: () => void;
  onDragEnd: () => void;
  onDrop: () => void;
}

export default function PageThumbnailCard({
  item,
  index,
  totalCount,
  docSizeBytes,
  selected,
  disabled,
  isDragTarget,
  onSelect,
  onMoveLeft,
  onMoveRight,
  onRotateRight,
  onDuplicate,
  onDelete,
  onDragStart,
  onDragEnter,
  onDragEnd,
  onDrop,
}: PageThumbnailCardProps) {
  const cardRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [inView, setInView] = useState(false);
  const [rendered, setRendered] = useState(false);
  const [renderFailed, setRenderFailed] = useState(false);

  useEffect(() => {
    const el = cardRef.current;
    if (!el) return;

    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          setInView(true);
        }
      },
      { rootMargin: "240px" },
    );

    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (!inView || !docSizeBytes) return;

    let disposed = false;
    let activeRenderTask: RenderTask | null = null;

    setRendered(false);
    setRenderFailed(false);

    const cancelQueue = scheduleThumbnailRender(async () => {
      if (disposed) return;
      try {
        const doc = await acquirePdfDocument(item.docId, docSizeBytes);
        if (disposed) return;
        const page = await doc.getPage(item.sourcePage);
        if (disposed) {
          page.cleanup();
          return;
        }

        const effectiveRotation = (page.rotate + item.rotationDelta) % 360;
        const baseViewport = page.getViewport({ scale: 1, rotation: effectiveRotation });
        const dpr = Math.min(window.devicePixelRatio || 1, 1.5);
        const targetCssWidth = 160;
        const scale = (targetCssWidth * dpr) / Math.max(1, baseViewport.width);
        const viewport = page.getViewport({ scale, rotation: effectiveRotation });

        const canvas = canvasRef.current;
        if (!canvas || disposed) {
          page.cleanup();
          return;
        }

        const ctx = canvas.getContext("2d");
        if (!ctx) {
          page.cleanup();
          return;
        }

        canvas.width = Math.max(1, Math.floor(viewport.width));
        canvas.height = Math.max(1, Math.floor(viewport.height));

        activeRenderTask = page.render({ canvasContext: ctx, viewport, canvas });
        await activeRenderTask.promise;
        page.cleanup();

        if (!disposed) {
          setRendered(true);
        }
      } catch {
        if (!disposed) {
          setRenderFailed(true);
        }
      }
    });

    return () => {
      disposed = true;
      cancelQueue();
      activeRenderTask?.cancel();
    };
  }, [inView, item.docId, item.sourcePage, item.rotationDelta, docSizeBytes]);

  return (
    <div
      ref={cardRef}
      className={`thumb-card ${selected ? "selected" : ""} ${isDragTarget ? "drag-target" : ""}`}
      draggable={!disabled}
      onDragStart={onDragStart}
      onDragOver={(e) => {
        e.preventDefault();
        onDragEnter();
      }}
      onDragEnd={onDragEnd}
      onDrop={(e) => {
        e.preventDefault();
        onDrop();
      }}
    >
      <button
        type="button"
        className="thumb-select-area"
        onClick={onSelect}
        aria-label={`選擇第 ${index + 1} 頁`}
      >
        <div className="thumb-header">
          <span className="thumb-number">{index + 1}</span>
          <div className="thumb-tags">
            {item.rotationDelta !== 0 && (
              <span className="badge badge-active">+{item.rotationDelta}°</span>
            )}
            {item.isExternal && (
              <span className="badge badge-neutral" title={item.sourceName}>
                插入 p.{item.sourcePage}
              </span>
            )}
          </div>
        </div>

        <div className="thumb-canvas-box">
          <canvas
            ref={canvasRef}
            className="thumb-canvas"
            style={{ opacity: rendered ? 1 : 0 }}
          />
          {!rendered && !renderFailed && (
            <span className="thumb-placeholder">載入縮圖...</span>
          )}
          {renderFailed && <span className="thumb-placeholder">無法顯示</span>}
        </div>
      </button>

      <div className="thumb-actions">
        <button
          type="button"
          className="thumb-btn"
          disabled={disabled || index === 0}
          onClick={onMoveLeft}
          title="往上移"
          aria-label="往上移"
        >
          <IconArrowUp size={14} />
        </button>
        <button
          type="button"
          className="thumb-btn"
          disabled={disabled || index === totalCount - 1}
          onClick={onMoveRight}
          title="往下移"
          aria-label="往下移"
        >
          <IconArrowDown size={14} />
        </button>
        <button
          type="button"
          className="thumb-btn"
          disabled={disabled}
          onClick={onRotateRight}
          title="順時針旋轉 90 度"
          aria-label="順時針旋轉 90 度"
        >
          <IconRotateRight size={14} />
        </button>
        <button
          type="button"
          className="thumb-btn"
          disabled={disabled}
          onClick={onDuplicate}
          title="複製此頁"
          aria-label="複製此頁"
        >
          <IconCopy size={14} />
        </button>
        <button
          type="button"
          className="thumb-btn thumb-btn-danger"
          disabled={disabled || totalCount <= 1}
          onClick={onDelete}
          title="刪除此頁"
          aria-label="刪除此頁"
        >
          <IconTrash size={14} />
        </button>
      </div>
    </div>
  );
}
