import { useEffect, useRef, useState } from "react";
import type { RenderTask } from "pdfjs-dist";
import type { ManagedPageItem } from "../types";
import { acquirePdfDocument } from "../utils/pdfDocCache";

interface PageLargePreviewProps {
  item: ManagedPageItem;
  index: number;
  totalCount: number;
  docSizeBytes: number;
  zoomPercent: number;
  disabled: boolean;
  onSelectPage: (index: number) => void;
  onChangeZoom: (zoom: number) => void;
  onRotateLeft: () => void;
  onRotateRight: () => void;
  onDuplicate: () => void;
  onDelete: () => void;
}

const ZOOM_STEPS = [50, 75, 100, 125, 150, 200];

export default function PageLargePreview({
  item,
  index,
  totalCount,
  docSizeBytes,
  zoomPercent,
  disabled,
  onSelectPage,
  onChangeZoom,
  onRotateLeft,
  onRotateRight,
  onDuplicate,
  onDelete,
}: PageLargePreviewProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [rendering, setRendering] = useState(false);
  const [renderError, setRenderError] = useState<string | null>(null);
  const [pageInput, setPageInput] = useState(String(index + 1));

  useEffect(() => {
    setPageInput(String(index + 1));
  }, [index]);

  useEffect(() => {
    if (!docSizeBytes) return;

    let cancelled = false;
    let activeTask: RenderTask | null = null;
    setRendering(true);
    setRenderError(null);

    async function renderSelectedPage() {
      try {
        const doc = await acquirePdfDocument(item.docId, docSizeBytes);
        if (cancelled) return;
        const page = await doc.getPage(item.sourcePage);
        if (cancelled) {
          page.cleanup();
          return;
        }

        const effectiveRotation = (page.rotate + item.rotationDelta) % 360;
        const dpr = Math.min(window.devicePixelRatio || 1, 2);
        const cssScale = (zoomPercent / 100) * 0.88;
        const cssViewport = page.getViewport({
          scale: cssScale,
          rotation: effectiveRotation,
        });
        const renderViewport = page.getViewport({
          scale: cssScale * dpr,
          rotation: effectiveRotation,
        });

        const canvas = canvasRef.current;
        if (!canvas || cancelled) {
          page.cleanup();
          return;
        }
        const ctx = canvas.getContext("2d");
        if (!ctx) {
          page.cleanup();
          return;
        }

        canvas.width = Math.max(1, Math.floor(renderViewport.width));
        canvas.height = Math.max(1, Math.floor(renderViewport.height));
        canvas.style.width = `${Math.floor(cssViewport.width)}px`;
        canvas.style.height = `${Math.floor(cssViewport.height)}px`;

        activeTask = page.render({
          canvasContext: ctx,
          viewport: renderViewport,
          canvas,
        });
        await activeTask.promise;
        page.cleanup();

        if (!cancelled) {
          setRendering(false);
        }
      } catch (err) {
        if (!cancelled) {
          setRendering(false);
          const msg = err instanceof Error ? err.message : String(err);
          if (!msg.toLowerCase().includes("cancel")) {
            setRenderError("無法渲染此頁預覽。");
          }
        }
      }
    }

    void renderSelectedPage();

    return () => {
      cancelled = true;
      activeTask?.cancel();
    };
  }, [item.docId, item.sourcePage, item.rotationDelta, docSizeBytes, zoomPercent]);

  function stepZoom(direction: -1 | 1) {
    const currentIdx = ZOOM_STEPS.findIndex((z) => z >= zoomPercent);
    const baseIdx = currentIdx === -1 ? ZOOM_STEPS.length - 1 : currentIdx;
    const nextIdx = Math.max(0, Math.min(ZOOM_STEPS.length - 1, baseIdx + direction));
    onChangeZoom(ZOOM_STEPS[nextIdx]);
  }

  function commitPageJump() {
    const num = Number(pageInput);
    if (Number.isInteger(num) && num >= 1 && num <= totalCount) {
      onSelectPage(num - 1);
    } else {
      setPageInput(String(index + 1));
    }
  }

  return (
    <div className="preview-pane">
      <div className="preview-toolbar">
        <div className="btn-group">
          <button
            type="button"
            className="btn btn-sm"
            disabled={index <= 0}
            onClick={() => onSelectPage(index - 1)}
          >
            上一頁
          </button>
          <span className="preview-page-jump">
            <input
              type="text"
              className="input-page-num"
              value={pageInput}
              aria-label="跳至頁碼"
              onChange={(e) => setPageInput(e.target.value)}
              onBlur={commitPageJump}
              onKeyDown={(e) => {
                if (e.key === "Enter") commitPageJump();
              }}
            />
            <span>/ {totalCount}</span>
          </span>
          <button
            type="button"
            className="btn btn-sm"
            disabled={index >= totalCount - 1}
            onClick={() => onSelectPage(index + 1)}
          >
            下一頁
          </button>
        </div>

        <div className="btn-group">
          <button
            type="button"
            className="btn btn-sm"
            disabled={zoomPercent <= ZOOM_STEPS[0]}
            onClick={() => stepZoom(-1)}
          >
            −
          </button>
          <button
            type="button"
            className="btn btn-sm"
            onClick={() => onChangeZoom(100)}
            title="重設為 100%"
          >
            {zoomPercent}%
          </button>
          <button
            type="button"
            className="btn btn-sm"
            disabled={zoomPercent >= ZOOM_STEPS[ZOOM_STEPS.length - 1]}
            onClick={() => stepZoom(1)}
          >
            +
          </button>
        </div>
      </div>

      <div className="preview-subbar">
        <span className="meta-text" title={item.sourceName}>
          來源：{item.sourceName} · 原第 {item.sourcePage} 頁
          {item.rotationDelta !== 0 ? ` · 旋轉 +${item.rotationDelta}°` : ""}
        </span>
        <div className="btn-group">
          <button
            type="button"
            className="btn btn-sm"
            disabled={disabled}
            onClick={onRotateLeft}
          >
            向左旋轉
          </button>
          <button
            type="button"
            className="btn btn-sm"
            disabled={disabled}
            onClick={onRotateRight}
          >
            向右旋轉
          </button>
          <button
            type="button"
            className="btn btn-sm"
            disabled={disabled}
            onClick={onDuplicate}
          >
            複製此頁
          </button>
          <button
            type="button"
            className="btn btn-sm btn-danger"
            disabled={disabled || totalCount <= 1}
            onClick={onDelete}
          >
            刪除此頁
          </button>
        </div>
      </div>

      <div className="preview-stage">
        {renderError ? (
          <div className="notice notice-err">{renderError}</div>
        ) : (
          <canvas
            ref={canvasRef}
            className="preview-large-canvas"
            style={{ opacity: rendering ? 0.65 : 1 }}
          />
        )}
      </div>
    </div>
  );
}
