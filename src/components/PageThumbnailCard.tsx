import React, { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import * as pdfjsLib from "pdfjs-dist";
import type { PDFDocumentProxy, RenderTask } from "pdfjs-dist";
import type { ManagedPageItem } from "../types";
import type {
  AddedAnnotationObject,
  AddedImageObject,
  AddedShapeObject,
  AddedTextBox,
  EditorPageObjects,
  NativeImageEdit,
  NativeTextEdit,
} from "../store/useEditorStore";
import { acquirePdfDocument, scheduleThumbnailRender } from "../utils/pdfDocCache";
import {
  IconArrowDown,
  IconArrowUp,
  IconCopy,
  IconRotateRight,
  IconTrash,
} from "./EditorIcons";

export interface ThumbnailPageEdits {
  sourcePath: string;
  pageObj?: EditorPageObjects;
  textEdits: NativeTextEdit[];
  imageEdits: NativeImageEdit[];
  addedTexts: AddedTextBox[];
  addedImages: AddedImageObject[];
  addedShapes: AddedShapeObject[];
  addedAnnotations: AddedAnnotationObject[];
}

interface PageThumbnailCardProps {
  item: ManagedPageItem;
  index: number;
  totalCount: number;
  docSizeBytes: number;
  selected: boolean;
  disabled: boolean;
  isDragTarget: boolean;
  isDraggingSelf?: boolean;
  insertIndicator?: "before" | "after" | null;
  pageEdits?: ThumbnailPageEdits;
  editRevisionKey?: string;
  onSelect: () => void;
  onMoveLeft: () => void;
  onMoveRight: () => void;
  onRotateRight: () => void;
  onDuplicate: () => void;
  onDelete: () => void;
  onDragStart?: () => void;
  onDragEnter?: () => void;
  onDragEnd?: () => void;
  onDrop?: () => void;
  onReorderPointerDown?: (e: React.PointerEvent<HTMLDivElement>) => void;
}

const thumbCleanPdfCache = new Map<string, Uint8Array>();

function loadImageElement(src: string): Promise<HTMLImageElement | null> {
  return new Promise((resolve) => {
    const img = new Image();
    img.onload = () => resolve(img);
    img.onerror = () => resolve(null);
    img.src = src;
  });
}

function PageThumbnailCardInner({
  item,
  index,
  totalCount,
  docSizeBytes,
  selected,
  disabled,
  isDragTarget,
  isDraggingSelf = false,
  insertIndicator = null,
  pageEdits,
  editRevisionKey = "",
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
  onReorderPointerDown,
}: PageThumbnailCardProps) {
  const cardRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [inView, setInView] = useState(false);
  const [rendered, setRendered] = useState(false);
  const [renderFailed, setRenderFailed] = useState(false);
  const hasRenderedOnceRef = useRef(false);
  const pageEditsRef = useRef(pageEdits);
  pageEditsRef.current = pageEdits;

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
    let ownedCleanDoc: PDFDocumentProxy | null = null;
    let cancelQueue: (() => void) | null = null;

    const run = () => {
      cancelQueue = scheduleThumbnailRender(async () => {
        if (disposed) return;
        try {
          const editsSnap = pageEditsRef.current;
          const omitSet = new Set<number>();
          const imageTransforms: Array<{
            opIndex: number;
            x: number;
            y: number;
            width: number;
            height: number;
          }> = [];

          if (editsSnap) {
            for (const te of editsSnap.textEdits) {
              if (te.opIndices && te.opIndices.length > 0) {
                for (const op of te.opIndices) omitSet.add(op);
              } else {
                omitSet.add(te.opIndex);
              }
            }
            for (const ie of editsSnap.imageEdits) {
              if (ie.deleted) {
                omitSet.add(ie.opIndex);
              } else {
                const orig = editsSnap.pageObj?.images.find((im) => im.id === ie.imageId);
                if (
                  !orig ||
                  Math.abs(ie.x - orig.x) > 0.1 ||
                  Math.abs(ie.y - orig.y) > 0.1 ||
                  Math.abs(ie.width - orig.width) > 0.1 ||
                  Math.abs(ie.height - orig.height) > 0.1
                ) {
                  imageTransforms.push({
                    opIndex: ie.opIndex,
                    x: ie.x,
                    y: ie.y,
                    width: Math.max(4, ie.width),
                    height: Math.max(4, ie.height),
                  });
                }
              }
            }
          }

          const omitList = Array.from(omitSet).sort((a, b) => a - b);
          let doc: PDFDocumentProxy;
          let renderPageNum = item.sourcePage;

          if (editsSnap && (omitList.length > 0 || imageTransforms.length > 0)) {
            const trKey = imageTransforms
              .map((t) => `${t.opIndex}:${t.x.toFixed(1)},${t.y.toFixed(1)},${t.width.toFixed(1)},${t.height.toFixed(1)}`)
              .join("|");
            const cacheKey = `${editsSnap.sourcePath}::${item.sourcePage}::${omitList.join(",")}::${trKey}`;
            let cleanBytes = thumbCleanPdfCache.get(cacheKey);
            if (!cleanBytes) {
              const raw = await invoke<number[]>("editor_build_clean_page_pdf", {
                path: editsSnap.sourcePath,
                pageNumber: item.sourcePage,
                omitOpIndices: omitList,
                imageTransforms,
              });
              cleanBytes = new Uint8Array(raw);
              if (thumbCleanPdfCache.size >= 30) {
                const oldest = thumbCleanPdfCache.keys().next().value;
                if (oldest) thumbCleanPdfCache.delete(oldest);
              }
              thumbCleanPdfCache.set(cacheKey, cleanBytes);
            }
            if (disposed) return;
            ownedCleanDoc = await pdfjsLib.getDocument({ data: cleanBytes.slice() }).promise;
            if (disposed) {
              await ownedCleanDoc.destroy();
              ownedCleanDoc = null;
              return;
            }
            doc = ownedCleanDoc;
            renderPageNum = 1;
          } else {
            doc = await acquirePdfDocument(item.docId, docSizeBytes);
          }

          if (disposed) return;
          const page = await doc.getPage(renderPageNum);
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
          const outW = Math.max(1, Math.floor(viewport.width));
          const outH = Math.max(1, Math.floor(viewport.height));

          // Render to offscreen canvas first so thumbnails never flicker during live edit sync.
          const off = document.createElement("canvas");
          off.width = outW;
          off.height = outH;
          const offCtx = off.getContext("2d");
          if (!offCtx) {
            page.cleanup();
            return;
          }

          activeRenderTask = page.render({ canvasContext: offCtx, viewport, canvas: off });
          await activeRenderTask.promise;
          page.cleanup();
          if (disposed) return;

          // Composite edits onto the thumbnail when present.
          if (editsSnap && effectiveRotation === 0) {
            const pdfW = Math.max(1, baseViewport.width);
            const pdfH = Math.max(1, baseViewport.height);
            const sx = outW / pdfW;
            const sy = outH / pdfH;

            // 1. Modified native text runs
            for (const te of editsSnap.textEdits) {
              if (te.deleted || !te.newText) continue;
              const fsPx = Math.max(2, te.fontSize * sy);
              const lineH =
                te.lineHeight && te.lineHeight > te.fontSize * 0.8
                  ? te.lineHeight * sy
                  : fsPx * 1.25;
              const lines = te.newText.split("\n");
              offCtx.save();
              offCtx.fillStyle = te.color || "#111111";
              offCtx.font = `${fsPx}px "Microsoft JhengHei", sans-serif`;
              offCtx.textBaseline = "bottom";
              const bottomY = (pdfH - te.y) * sy;
              const startY = bottomY - (lines.length - 1) * lineH;
              lines.forEach((line, li) => {
                offCtx.fillText(line, te.x * sx, startY + li * lineH);
              });
              offCtx.restore();
            }

            // 2. Added shapes
            for (const sh of editsSnap.addedShapes) {
              offCtx.save();
              offCtx.strokeStyle = sh.strokeColor;
              offCtx.lineWidth = Math.max(0.75, sh.strokeWidth * sx);
              if (sh.fillColor) offCtx.fillStyle = sh.fillColor;
              if (sh.kind === "line") {
                const x1 = sh.x * sx;
                const y1 = (pdfH - sh.y) * sy;
                const x2 = (sh.x + sh.width) * sx;
                const y2 = (pdfH - (sh.y + sh.height)) * sy;
                const cx = (x1 + x2) / 2;
                const cy = (y1 + y2) / 2;
                if (sh.rotation) {
                  offCtx.translate(cx, cy);
                  offCtx.rotate((sh.rotation * Math.PI) / 180);
                  offCtx.translate(-cx, -cy);
                }
                offCtx.beginPath();
                offCtx.moveTo(x1, y1);
                offCtx.lineTo(x2, y2);
                offCtx.stroke();
              } else {
                const x = sh.x * sx;
                const y = (pdfH - sh.y - sh.height) * sy;
                const w = sh.width * sx;
                const h = sh.height * sy;
                const cx = x + w / 2;
                const cy = y + h / 2;
                if (sh.rotation) {
                  offCtx.translate(cx, cy);
                  offCtx.rotate((sh.rotation * Math.PI) / 180);
                  offCtx.translate(-cx, -cy);
                }
                offCtx.beginPath();
                if (sh.kind === "rect") {
                  offCtx.rect(x, y, w, h);
                } else {
                  offCtx.ellipse(cx, cy, Math.abs(w) / 2, Math.abs(h) / 2, 0, 0, Math.PI * 2);
                }
                if (sh.fillColor) offCtx.fill();
                offCtx.stroke();
              }
              offCtx.restore();
            }

            // 3. Added images (with crop & rotation)
            for (const img of editsSnap.addedImages) {
              const el = await loadImageElement(img.previewDataUrl);
              if (disposed || !el) continue;
              const x = img.x * sx;
              const y = (pdfH - img.y - img.height) * sy;
              const w = img.width * sx;
              const h = img.height * sy;
              const srcX = el.naturalWidth * img.cropLeft;
              const srcY = el.naturalHeight * img.cropTop;
              const srcW = Math.max(1, el.naturalWidth * (1 - img.cropLeft - img.cropRight));
              const srcH = Math.max(1, el.naturalHeight * (1 - img.cropTop - img.cropBottom));
              const dstX = x + w * img.cropLeft;
              const dstY = y + h * img.cropTop;
              const dstW = w * (1 - img.cropLeft - img.cropRight);
              const dstH = h * (1 - img.cropTop - img.cropBottom);
              offCtx.save();
              if (img.rotation) {
                const cx = x + w / 2;
                const cy = y + h / 2;
                offCtx.translate(cx, cy);
                offCtx.rotate((img.rotation * Math.PI) / 180);
                offCtx.translate(-cx, -cy);
              }
              offCtx.drawImage(el, srcX, srcY, srcW, srcH, dstX, dstY, dstW, dstH);
              offCtx.restore();
            }

            // 4. Added text boxes
            for (const tb of editsSnap.addedTexts) {
              if (!tb.text) continue;
              const x = tb.x * sx;
              const y = (pdfH - tb.y - tb.height) * sy;
              const w = tb.width * sx;
              const h = tb.height * sy;
              const fsPx = Math.max(2, tb.fontSize * sy);
              offCtx.save();
              if (tb.rotation) {
                const cx = x + w / 2;
                const cy = y + h / 2;
                offCtx.translate(cx, cy);
                offCtx.rotate((tb.rotation * Math.PI) / 180);
                offCtx.translate(-cx, -cy);
              }
              offCtx.fillStyle = tb.color || "#111111";
              offCtx.font = `${fsPx}px "Microsoft JhengHei", sans-serif`;
              offCtx.textBaseline = "top";
              offCtx.textAlign = tb.align || "left";
              const textX =
                tb.align === "center" ? x + w / 2 : tb.align === "right" ? x + w : x;
              tb.text.split("\n").forEach((line, li) => {
                offCtx.fillText(line, textX, y + li * fsPx * 1.25);
              });
              offCtx.restore();
            }

            // 5. Added annotations
            for (const an of editsSnap.addedAnnotations) {
              const x = an.x * sx;
              const y = (pdfH - an.y - an.height) * sy;
              const w = an.width * sx;
              const h = an.height * sy;
              offCtx.save();
              offCtx.fillStyle = an.color || "#FEF08A";
              offCtx.fillRect(x, y, w, h);
              offCtx.strokeStyle = "rgba(0,0,0,0.2)";
              offCtx.lineWidth = 0.75;
              offCtx.strokeRect(x, y, w, h);
              offCtx.restore();
            }
          }

          if (disposed) return;
          const canvas = canvasRef.current;
          if (!canvas) return;
          if (canvas.width !== outW || canvas.height !== outH) {
            canvas.width = outW;
            canvas.height = outH;
          }
          const ctx = canvas.getContext("2d");
          if (ctx) {
            ctx.clearRect(0, 0, outW, outH);
            ctx.drawImage(off, 0, 0);
          }

          hasRenderedOnceRef.current = true;
          setRendered(true);
          setRenderFailed(false);
        } catch {
          if (!disposed && !hasRenderedOnceRef.current) {
            setRenderFailed(true);
          }
        }
      });
    };

    // Debounce live edit updates so rapid typing only refreshes the thumbnail after a short pause.
    const delayMs = hasRenderedOnceRef.current && editRevisionKey !== "" ? 180 : 0;
    const timer = delayMs > 0 ? window.setTimeout(run, delayMs) : null;
    if (timer === null) run();

    return () => {
      disposed = true;
      if (timer !== null) window.clearTimeout(timer);
      cancelQueue?.();
      activeRenderTask?.cancel();
      if (ownedCleanDoc) {
        void ownedCleanDoc.destroy().catch(() => {});
      }
    };
  }, [inView, item.docId, item.sourcePage, item.rotationDelta, docSizeBytes, editRevisionKey]);

  const usePointerReorder = typeof onReorderPointerDown === "function";

  return (
    <div
      ref={cardRef}
      data-thumb-index={index}
      className={`thumb-card ${selected ? "selected" : ""} ${
        isDragTarget ? "drag-target" : ""
      } ${isDraggingSelf ? "dragging-self" : ""} ${
        insertIndicator === "before" ? "insert-before" : ""
      } ${insertIndicator === "after" ? "insert-after" : ""}`}
      draggable={!disabled && !usePointerReorder}
      onPointerDown={usePointerReorder && !disabled ? onReorderPointerDown : undefined}
      onDragStart={usePointerReorder ? undefined : onDragStart}
      onDragOver={
        usePointerReorder
          ? undefined
          : (e) => {
              e.preventDefault();
              onDragEnter?.();
            }
      }
      onDragEnd={usePointerReorder ? undefined : onDragEnd}
      onDrop={
        usePointerReorder
          ? undefined
          : (e) => {
              e.preventDefault();
              onDrop?.();
            }
      }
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

const PageThumbnailCard = React.memo(PageThumbnailCardInner);
export default PageThumbnailCard;
