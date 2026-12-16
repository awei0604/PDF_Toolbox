import React, { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import UploadDropzone from "../components/UploadDropzone";
import { acquirePdfDocument } from "../utils/pdfDocCache";
import { EDITOR_SHORTCUTS, handleEditorKeyDown } from "../utils/editorShortcuts";
import {
  EditorTooltipButton,
  IconAnnotation,
  IconChevronLeft,
  IconChevronRight,
  IconCopy,
  IconEllipse,
  IconFolderOpen,
  IconImage,
  IconLine,
  IconPaste,
  IconRect,
  IconSave,
  IconSelect,
  IconText,
  IconTrash,
  IconUndo,
  IconRedo,
  IconZoomIn,
  IconZoomOut,
} from "../components/EditorIcons";
import { useEditorStore } from "../store/useEditorStore";

interface EditorPageProps {
  isDragging: boolean;
}

export default function EditorPage({ isDragging }: EditorPageProps) {
  const {
    docInfo,
    previewHandle,
    currentPage,
    zoom,
    activeTool,
    loadingDoc,
    loadingPage,
    saving,
    error,
    statusMessage,
    lastSavedPath,
    pageObjects,
    fonts,
    edits,
    undoStack,
    redoStack,
    hasUnsavedChanges,
    selected,
    clipboard,
    openPdfDialog,
    closeDocument,
    setCurrentPage,
    setZoom,
    setActiveTool,
    setSelected,
    setError,
    importFontDialog,
    updateNativeText,
    deleteNativeText,
    updateNativeImage,
    deleteNativeImage,
    addTextBox,
    updateAddedText,
    addImageFromDialog,
    updateAddedImage,
    addShape,
    updateAddedShape,
    addAnnotation,
    updateAddedAnnotation,
    deleteSelected,
    copySelected,
    pasteClipboard,
    undo,
    redo,
    saveAsDialog,
  } = useEditorStore();

  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [canvasSize, setCanvasSize] = useState<{ width: number; height: number }>({
    width: 595,
    height: 842,
  });
  const [renderError, setRenderError] = useState<string | null>(null);
  const [editingTextId, setEditingTextId] = useState<string | null>(null);
  const [editingAnnotId, setEditingAnnotId] = useState<string | null>(null);
  const [editingNativeTextId, setEditingNativeTextId] = useState<string | null>(null);
  const [croppingImageId, setCroppingImageId] = useState<string | null>(null);
  const [cropDragState, setCropDragState] = useState<{
    id: string;
    edge: "top" | "bottom" | "left" | "right";
    startClientX: number;
    startClientY: number;
    imgW: number;
    imgH: number;
    orig: { top: number; right: number; bottom: number; left: number };
    cur: { top: number; right: number; bottom: number; left: number };
  } | null>(null);
  const [pdfjsLines, setPdfjsLines] = useState<Array<{ y: number; minX: number; maxX: number }>>([]);
  const [drawShapeState, setDrawShapeState] = useState<{
    kind: "rect" | "line" | "ellipse";
    startX: number;
    startY: number;
    curX: number;
    curY: number;
  } | null>(null);
  const overlayRef = useRef<HTMLDivElement | null>(null);
  const [dragState, setDragState] = useState<{
    kind: "addedText" | "addedImage" | "addedShape" | "addedAnnotation";
    id: string;
    startClientX: number;
    startClientY: number;
    origX: number;
    origY: number;
    dx: number;
    dy: number;
  } | null>(null);
  const [transformState, setTransformState] = useState<{
    mode:
      | "resize-nw"
      | "resize-ne"
      | "resize-sw"
      | "resize-se"
      | "line-start"
      | "line-end"
      | "rotate";
    kind: "addedText" | "addedImage" | "addedShape" | "addedAnnotation";
    id: string;
    startClientX: number;
    startClientY: number;
    origX: number;
    origY: number;
    origW: number;
    origH: number;
    origRot: number;
    curX: number;
    curY: number;
    curW: number;
    curH: number;
    curRot: number;
    centerClientX: number;
    centerClientY: number;
  } | null>(null);

  const currentPageObj = pageObjects[currentPage];
  const pdfWidth = currentPageObj?.width ?? 595.28;
  const pdfHeight = currentPageObj?.height ?? 841.89;
  const scaleX = canvasSize.width / pdfWidth;
  const scaleY = canvasSize.height / pdfHeight;

  function resolveCssFontFamily(fontPath: string | null | undefined): string | undefined {
    if (!fontPath) return undefined;
    const found = fonts.find((f) => f.path === fontPath);
    if (!found) return undefined;
    return `"${found.family}", "${found.postscriptName}", sans-serif`;
  }

  // Returns the resize cursor whose double-arrow aligns with the rotated corner-to-center diagonal
  function getRotatedResizeCursor(baseAngleDeg: number, rotDeg: number): string {
    const a = (((baseAngleDeg + rotDeg) % 180) + 180) % 180;
    if (a < 22.5 || a >= 157.5) return "ew-resize";
    if (a < 67.5) return "nwse-resize";
    if (a < 112.5) return "ns-resize";
    return "nesw-resize";
  }

  // Handle dragging of the 4 mid-edge black crop bars on an uploaded image
  useEffect(() => {
    if (!cropDragState) return;

    function onPointerMove(e: PointerEvent) {
      setCropDragState((prev) => {
        if (!prev) return null;
        const dxFrac = (e.clientX - prev.startClientX) / (prev.imgW * scaleX);
        const dyFrac = (e.clientY - prev.startClientY) / (prev.imgH * scaleY);
        const next = { ...prev.orig };
        if (prev.edge === "top") {
          next.top = Math.max(0, Math.min(0.9 - prev.orig.bottom, prev.orig.top + dyFrac));
        } else if (prev.edge === "bottom") {
          next.bottom = Math.max(0, Math.min(0.9 - prev.orig.top, prev.orig.bottom - dyFrac));
        } else if (prev.edge === "left") {
          next.left = Math.max(0, Math.min(0.9 - prev.orig.right, prev.orig.left + dxFrac));
        } else if (prev.edge === "right") {
          next.right = Math.max(0, Math.min(0.9 - prev.orig.left, prev.orig.right - dxFrac));
        }
        return { ...prev, cur: next };
      });
    }

    function onPointerUp() {
      const cd = cropDragState!;
      updateAddedImage(cd.id, {
        cropTop: Math.round(cd.cur.top * 1000) / 1000,
        cropRight: Math.round(cd.cur.right * 1000) / 1000,
        cropBottom: Math.round(cd.cur.bottom * 1000) / 1000,
        cropLeft: Math.round(cd.cur.left * 1000) / 1000,
      });
      setCropDragState(null);
    }

    window.addEventListener("pointermove", onPointerMove);
    window.addEventListener("pointerup", onPointerUp);
    return () => {
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
    };
  }, [cropDragState, scaleX, scaleY, updateAddedImage]);

  // Handle interactive corner resize (in rotated local axes), line endpoint drag, and center-fixed rotation
  useEffect(() => {
    if (!transformState) return;

    function onPointerMove(e: PointerEvent) {
      setTransformState((prev) => {
        if (!prev) return null;
        if (prev.mode === "rotate") {
          const angle =
            (Math.atan2(e.clientY - prev.centerClientY, e.clientX - prev.centerClientX) * 180) /
              Math.PI +
            90;
          const normalized = Math.round(((angle % 360) + 360) % 360);
          return { ...prev, curRot: normalized };
        }

        const dxPdf = (e.clientX - prev.startClientX) / scaleX;
        const dyPdf = -(e.clientY - prev.startClientY) / scaleY;

        if (prev.mode === "line-start" || prev.mode === "line-end") {
          // Compute world-space endpoints of the rotated line, then move the dragged endpoint
          const cx = prev.origX + prev.origW / 2;
          const cy = prev.origY + prev.origH / 2;
          const rad = (-prev.origRot * Math.PI) / 180;
          const cos = Math.cos(rad);
          const sin = Math.sin(rad);
          const rotPt = (px: number, py: number) => ({
            x: cx + (px - cx) * cos - (py - cy) * sin,
            y: cy + (px - cx) * sin + (py - cy) * cos,
          });
          const p1 = rotPt(prev.origX, prev.origY);
          const p2 = rotPt(prev.origX + prev.origW, prev.origY + prev.origH);
          const n1 = prev.mode === "line-start" ? { x: p1.x + dxPdf, y: p1.y + dyPdf } : p1;
          const n2 = prev.mode === "line-end" ? { x: p2.x + dxPdf, y: p2.y + dyPdf } : p2;
          return {
            ...prev,
            curX: Math.round(n1.x * 10) / 10,
            curY: Math.round(n1.y * 10) / 10,
            curW: Math.round((n2.x - n1.x) * 10) / 10,
            curH: Math.round((n2.y - n1.y) * 10) / 10,
            curRot: 0,
          };
        }

        // Project pointer delta into the object's local rotated axes
        const rad = (prev.origRot * Math.PI) / 180;
        const cos = Math.cos(rad);
        const sin = Math.sin(rad);
        // Screen delta in PDF-scale units (right = +x, down = +y)
        const sdx = dxPdf;
        const sdy = -dyPdf;
        const localDx = sdx * cos + sdy * sin;
        const localDy = -sdx * sin + sdy * cos;

        let nx = prev.origX;
        let ny = prev.origY;
        let nw = prev.origW;
        let nh = prev.origH;

        if (prev.mode === "resize-se") {
          nw = Math.max(12, prev.origW + localDx);
          nh = Math.max(12, prev.origH + localDy);
          ny = prev.origY + (prev.origH - nh);
        } else if (prev.mode === "resize-ne") {
          nw = Math.max(12, prev.origW + localDx);
          nh = Math.max(12, prev.origH - localDy);
        } else if (prev.mode === "resize-sw") {
          nw = Math.max(12, prev.origW - localDx);
          nx = prev.origX + (prev.origW - nw);
          nh = Math.max(12, prev.origH + localDy);
          ny = prev.origY + (prev.origH - nh);
        } else if (prev.mode === "resize-nw") {
          nw = Math.max(12, prev.origW - localDx);
          nx = prev.origX + (prev.origW - nw);
          nh = Math.max(12, prev.origH - localDy);
        }

        return {
          ...prev,
          curX: Math.round(nx * 10) / 10,
          curY: Math.round(ny * 10) / 10,
          curW: Math.round(nw * 10) / 10,
          curH: Math.round(nh * 10) / 10,
        };
      });
    }

    function onPointerUp() {
      const ts = transformState!;
      const patch =
        ts.mode === "rotate"
          ? { rotation: ts.curRot }
          : ts.mode === "line-start" || ts.mode === "line-end"
            ? { x: ts.curX, y: ts.curY, width: ts.curW, height: ts.curH, rotation: 0 }
            : { x: ts.curX, y: ts.curY, width: ts.curW, height: ts.curH };
      if (ts.kind === "addedText") {
        updateAddedText(ts.id, patch);
      } else if (ts.kind === "addedImage") {
        updateAddedImage(ts.id, patch);
      } else if (ts.kind === "addedShape") {
        updateAddedShape(ts.id, patch);
      } else if (ts.kind === "addedAnnotation") {
        updateAddedAnnotation(ts.id, patch);
      }
      setTransformState(null);
    }

    window.addEventListener("pointermove", onPointerMove);
    window.addEventListener("pointerup", onPointerUp);
    return () => {
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
    };
  }, [
    transformState,
    scaleX,
    scaleY,
    updateAddedText,
    updateAddedImage,
    updateAddedShape,
    updateAddedAnnotation,
  ]);

  function startTransform(
    e: React.PointerEvent,
    mode:
      | "resize-nw"
      | "resize-ne"
      | "resize-sw"
      | "resize-se"
      | "line-start"
      | "line-end"
      | "rotate",
    kind: "addedText" | "addedImage" | "addedShape" | "addedAnnotation",
    id: string,
    x: number,
    y: number,
    w: number,
    h: number,
    rot: number,
    customCenter?: { cx: number; cy: number },
  ) {
    e.stopPropagation();
    e.preventDefault();
    const rect = overlayRef.current?.getBoundingClientRect();
    let centerClientX: number;
    let centerClientY: number;
    if (customCenter) {
      centerClientX = (rect?.left ?? 0) + customCenter.cx;
      centerClientY = (rect?.top ?? 0) + customCenter.cy;
    } else {
      const css = pdfToCssRect(x, y, Math.abs(w), Math.abs(h));
      centerClientX = (rect?.left ?? 0) + css.left + css.width / 2;
      centerClientY = (rect?.top ?? 0) + css.top + css.height / 2;
    }
    setTransformState({
      mode,
      kind,
      id,
      startClientX: e.clientX,
      startClientY: e.clientY,
      origX: x,
      origY: y,
      origW: w,
      origH: h,
      origRot: rot,
      curX: x,
      curY: y,
      curW: w,
      curH: h,
      curRot: rot,
      centerClientX,
      centerClientY,
    });
  }

  function renderTransformHandles(
    kind: "addedText" | "addedImage" | "addedShape" | "addedAnnotation",
    id: string,
    x: number,
    y: number,
    w: number,
    h: number,
    rot: number,
  ) {
    const nwseCursor = getRotatedResizeCursor(45, rot);
    const neswCursor = getRotatedResizeCursor(135, rot);
    return (
      <>
        <div
          className="editor-handle editor-handle-rotate"
          title="拖曳旋轉"
          onPointerDown={(e) => startTransform(e, "rotate", kind, id, x, y, w, h, rot)}
        />
        <div
          className="editor-handle editor-handle-nw"
          style={{ cursor: nwseCursor }}
          title="調整大小"
          onPointerDown={(e) => startTransform(e, "resize-nw", kind, id, x, y, w, h, rot)}
        />
        <div
          className="editor-handle editor-handle-ne"
          style={{ cursor: neswCursor }}
          title="調整大小"
          onPointerDown={(e) => startTransform(e, "resize-ne", kind, id, x, y, w, h, rot)}
        />
        <div
          className="editor-handle editor-handle-sw"
          style={{ cursor: neswCursor }}
          title="調整大小"
          onPointerDown={(e) => startTransform(e, "resize-sw", kind, id, x, y, w, h, rot)}
        />
        <div
          className="editor-handle editor-handle-se"
          style={{ cursor: nwseCursor }}
          title="調整大小"
          onPointerDown={(e) => startTransform(e, "resize-se", kind, id, x, y, w, h, rot)}
        />
      </>
    );
  }

  // Handle rubber-band drawing of shapes & lines along mouse trajectory
  useEffect(() => {
    if (!drawShapeState) return;

    function clientToPdf(clientX: number, clientY: number) {
      const rect = overlayRef.current?.getBoundingClientRect();
      if (!rect) return { x: 0, y: 0 };
      const x = Math.max(0, Math.min(pdfWidth, (clientX - rect.left) / scaleX));
      const y = Math.max(0, Math.min(pdfHeight, pdfHeight - (clientY - rect.top) / scaleY));
      return { x, y };
    }

    function onPointerMove(e: PointerEvent) {
      const pt = clientToPdf(e.clientX, e.clientY);
      setDrawShapeState((prev) => (prev ? { ...prev, curX: pt.x, curY: pt.y } : null));
    }

    function onPointerUp(e: PointerEvent) {
      const pt = clientToPdf(e.clientX, e.clientY);
      const { kind, startX, startY } = drawShapeState!;
      if (kind === "line") {
        const dx = pt.x - startX;
        const dy = pt.y - startY;
        const dist = Math.hypot(dx, dy);
        if (dist < 4) {
          addShape(currentPage, "line", startX, startY, 100, 0);
        } else {
          addShape(
            currentPage,
            "line",
            Math.round(startX * 10) / 10,
            Math.round(startY * 10) / 10,
            Math.round(dx * 10) / 10,
            Math.round(dy * 10) / 10,
          );
        }
      } else {
        const minX = Math.min(startX, pt.x);
        const minY = Math.min(startY, pt.y);
        const w = Math.abs(pt.x - startX);
        const h = Math.abs(pt.y - startY);
        if (w < 4 && h < 4) {
          addShape(currentPage, kind, Math.max(0, startX), Math.max(0, startY - 60), 120, 60);
        } else {
          addShape(
            currentPage,
            kind,
            Math.round(minX * 10) / 10,
            Math.round(minY * 10) / 10,
            Math.round(Math.max(8, w) * 10) / 10,
            Math.round(Math.max(8, h) * 10) / 10,
          );
        }
      }
      setDrawShapeState(null);
    }

    window.addEventListener("pointermove", onPointerMove);
    window.addEventListener("pointerup", onPointerUp);
    return () => {
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
    };
  }, [drawShapeState, currentPage, pdfWidth, pdfHeight, scaleX, scaleY, addShape]);

  // Helper to clamp an object's (x, y) strictly inside the PDF page bounds
  function clampToPage(x: number, y: number, w: number, h: number) {
    const absW = Math.abs(w);
    const absH = Math.abs(h);
    const minX = w >= 0 ? 0 : absW;
    const maxX = w >= 0 ? Math.max(0, pdfWidth - absW) : pdfWidth;
    const minY = h >= 0 ? 0 : absH;
    const maxY = h >= 0 ? Math.max(0, pdfHeight - absH) : pdfHeight;
    return {
      x: Math.round(Math.max(minX, Math.min(maxX, x)) * 10) / 10,
      y: Math.round(Math.max(minY, Math.min(maxY, y)) * 10) / 10,
    };
  }

  // Handle pointer dragging of added objects on the canvas
  useEffect(() => {
    if (!dragState) return;

    function getDragItemDims() {
      const ds = dragState!;
      if (ds.kind === "addedText") {
        const it = edits.addedTexts.find((t) => t.id === ds.id);
        return { w: it?.width ?? 20, h: it?.height ?? 20 };
      }
      if (ds.kind === "addedImage") {
        const it = edits.addedImages.find((i) => i.id === ds.id);
        return { w: it?.width ?? 20, h: it?.height ?? 20 };
      }
      if (ds.kind === "addedShape") {
        const it = edits.addedShapes.find((s) => s.id === ds.id);
        return { w: it?.width ?? 20, h: it?.height ?? 20 };
      }
      const it = edits.addedAnnotations.find((a) => a.id === ds.id);
      return { w: it?.width ?? 20, h: it?.height ?? 20 };
    }

    function onPointerMove(e: PointerEvent) {
      const { w, h } = getDragItemDims();
      setDragState((prev) => {
        if (!prev) return null;
        const rawX = prev.origX + (e.clientX - prev.startClientX) / scaleX;
        const rawY = prev.origY - (e.clientY - prev.startClientY) / scaleY;
        const clamped = clampToPage(rawX, rawY, w, h);
        return {
          ...prev,
          dx: clamped.x - prev.origX,
          dy: clamped.y - prev.origY,
        };
      });
    }

    function onPointerUp(e: PointerEvent) {
      const { w, h } = getDragItemDims();
      const rawX = dragState!.origX + (e.clientX - dragState!.startClientX) / scaleX;
      const rawY = dragState!.origY - (e.clientY - dragState!.startClientY) / scaleY;
      const clamped = clampToPage(rawX, rawY, w, h);
      const moved =
        Math.abs(e.clientX - dragState!.startClientX) > 3 ||
        Math.abs(e.clientY - dragState!.startClientY) > 3;

      if (moved) {
        if (dragState!.kind === "addedText") {
          updateAddedText(dragState!.id, { x: clamped.x, y: clamped.y });
        } else if (dragState!.kind === "addedImage") {
          updateAddedImage(dragState!.id, { x: clamped.x, y: clamped.y });
        } else if (dragState!.kind === "addedShape") {
          updateAddedShape(dragState!.id, { x: clamped.x, y: clamped.y });
        } else if (dragState!.kind === "addedAnnotation") {
          updateAddedAnnotation(dragState!.id, { x: clamped.x, y: clamped.y });
        }
      } else if (dragState!.kind === "addedText") {
        setEditingTextId(dragState!.id);
      } else if (dragState!.kind === "addedAnnotation") {
        setEditingAnnotId(dragState!.id);
      }
      setDragState(null);
    }

    window.addEventListener("pointermove", onPointerMove);
    window.addEventListener("pointerup", onPointerUp);
    return () => {
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
    };
  }, [
    dragState,
    edits,
    pdfWidth,
    pdfHeight,
    scaleX,
    scaleY,
    updateAddedText,
    updateAddedImage,
    updateAddedShape,
    updateAddedAnnotation,
  ]);

  // Centralized keyboard shortcuts
  useEffect(() => {
    function onKeyDown(e: KeyboardEvent) {
      if (!useEditorStore.getState().docInfo) return;
      handleEditorKeyDown(e, {
        onSelectTool: (tool) => setActiveTool(tool),
        onUndo: () => undo(),
        onRedo: () => redo(),
        onCopy: () => copySelected(),
        onPaste: () => pasteClipboard(),
        onDelete: () => deleteSelected(),
        onSaveAs: () => void saveAsDialog(),
        onZoomIn: () => setZoom(useEditorStore.getState().zoom + 0.15),
        onZoomOut: () => setZoom(useEditorStore.getState().zoom - 0.15),
        onEscape: () => {
          setSelected(null);
          setActiveTool("select");
        },
      });
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    setActiveTool,
    undo,
    redo,
    copySelected,
    pasteClipboard,
    deleteSelected,
    saveAsDialog,
    setZoom,
    setSelected,
  ]);

  // Render current PDF page via PDF.js
  useEffect(() => {
    if (!previewHandle || !canvasRef.current) return;
    let cancelled = false;
    let renderTask: { cancel: () => void; promise: Promise<void> } | null = null;

    async function render() {
      try {
        setRenderError(null);
        const pdfDoc = await acquirePdfDocument(previewHandle!.docId, previewHandle!.sizeBytes);
        if (cancelled) return;
        const page = await pdfDoc.getPage(currentPage);
        if (cancelled) return;

        const dpr = window.devicePixelRatio || 1;
        const cssViewport = page.getViewport({ scale: zoom });
        const hiDpiViewport = page.getViewport({ scale: zoom * dpr });

        const canvas = canvasRef.current;
        if (!canvas || cancelled) return;
        canvas.width = Math.floor(hiDpiViewport.width);
        canvas.height = Math.floor(hiDpiViewport.height);
        canvas.style.width = `${Math.floor(cssViewport.width)}px`;
        canvas.style.height = `${Math.floor(cssViewport.height)}px`;
        setCanvasSize({
          width: Math.floor(cssViewport.width),
          height: Math.floor(cssViewport.height),
        });

        const ctx = canvas.getContext("2d");
        if (!ctx) return;
        ctx.clearRect(0, 0, canvas.width, canvas.height);

        renderTask = page.render({
          canvasContext: ctx,
          viewport: hiDpiViewport,
          canvas,
        }) as unknown as { cancel: () => void; promise: Promise<void> };
        await renderTask.promise;

        // Also read exact glyph-measured line spans from PDF.js so hover blue boxes cover every character
        try {
          const tc = await page.getTextContent();
          if (!cancelled) {
            const grouped: Array<{ y: number; minX: number; maxX: number }> = [];
            for (const rawItem of tc.items) {
              if (!("str" in rawItem) || !rawItem.str.trim()) continue;
              const tr = rawItem.transform;
              const ix = tr[4];
              const iy = tr[5];
              const iw = Math.max(rawItem.width || 0, 2);
              const existing = grouped.find((g) => Math.abs(g.y - iy) <= 5);
              if (existing) {
                existing.minX = Math.min(existing.minX, ix);
                existing.maxX = Math.max(existing.maxX, ix + iw);
              } else {
                grouped.push({ y: iy, minX: ix, maxX: ix + iw });
              }
            }
            setPdfjsLines(grouped);
          }
        } catch {
          // ignore text content extraction errors
        }
      } catch (err) {
        if (!cancelled) {
          const msg = String(err);
          if (!msg.includes("RenderingCancelledException")) {
            setRenderError(`頁面渲染失敗：${msg}`);
          }
        }
      }
    }

    void render();
    return () => {
      cancelled = true;
      try {
        renderTask?.cancel();
      } catch {
        // ignore
      }
    };
  }, [previewHandle, currentPage, zoom]);

  // Coordinate conversions between PDF user space (bottom-left) and CSS overlay (top-left)
  function pdfToCssRect(x: number, y: number, w: number, h: number) {
    return {
      left: x * scaleX,
      top: (pdfHeight - y - h) * scaleY,
      width: Math.max(8, w * scaleX),
      height: Math.max(8, h * scaleY),
    };
  }

  function handleOverlayPointerDown(e: React.PointerEvent<HTMLDivElement>) {
    if (!docInfo) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const clickX = Math.max(0, Math.min(pdfWidth, (e.clientX - rect.left) / scaleX));
    const clickY = Math.max(0, Math.min(pdfHeight, pdfHeight - (e.clientY - rect.top) / scaleY));

    if (activeTool === "select") {
      if (e.target === e.currentTarget) {
        setSelected(null);
        setEditingTextId(null);
        setEditingAnnotId(null);
        setEditingNativeTextId(null);
      }
      return;
    }

    e.preventDefault();
    setEditingTextId(null);
    setEditingAnnotId(null);
    setEditingNativeTextId(null);

    if (activeTool === "text") {
      addTextBox(currentPage, Math.round(clickX * 10) / 10, Math.max(0, Math.round((clickY - 36) * 10) / 10));
      return;
    }
    if (activeTool === "image") {
      void addImageFromDialog(currentPage, Math.round(clickX * 10) / 10, Math.round(clickY * 10) / 10);
      return;
    }
    if (activeTool === "rect" || activeTool === "line" || activeTool === "ellipse") {
      setDrawShapeState({
        kind: activeTool,
        startX: clickX,
        startY: clickY,
        curX: clickX,
        curY: clickY,
      });
      return;
    }
    if (activeTool === "annotation") {
      addAnnotation(currentPage, Math.round(clickX * 10) / 10, Math.round(clickY * 10) / 10);
    }
  }

  // Filter added objects for current page
  const pageAddedTexts = edits.addedTexts.filter((t) => t.pageNumber === currentPage);
  const pageAddedImages = edits.addedImages.filter((i) => i.pageNumber === currentPage);
  const pageAddedShapes = edits.addedShapes.filter((s) => s.pageNumber === currentPage);
  const pageAddedAnnotations = edits.addedAnnotations.filter((a) => a.pageNumber === currentPage);

  // Empty state (no PDF opened) — matches UploadDropzone & header layout of all other pages
  if (!docInfo) {
    return (
      <>
        <header className="page-header">
          <div>
            <h1 className="page-title">PDF 編輯器</h1>
            <p className="page-desc">
              直接選取並修改 PDF 既有文字、新增文字與圖形、加入註解。
            </p>
          </div>
        </header>

        <div className="page-body">
          {error && (
            <div className="alert-banner alert-error" role="alert">
              <span>{error}</span>
              <button type="button" className="btn-link" onClick={() => setError(null)}>
                關閉
              </button>
            </div>
          )}

          <section className="section">
            <UploadDropzone
              title="點擊或拖放單一 PDF 檔案至此"
              isDragging={isDragging}
              loading={loadingDoc}
              onSelect={() => void openPdfDialog()}
            />
          </section>
        </div>
      </>
    );
  }

  // Selected object lookup for Properties Panel
  const selectedNativeText =
    selected?.kind === "nativeText"
      ? pageObjects[selected.pageNumber]?.textRuns.find((r) => r.id === selected.id) ?? null
      : null;
  const selectedNativeTextEdit = selectedNativeText
    ? edits.textEdits[selectedNativeText.id] ?? null
    : null;

  const selectedNativeImage =
    selected?.kind === "nativeImage"
      ? pageObjects[selected.pageNumber]?.images.find((i) => i.id === selected.id) ?? null
      : null;
  const selectedNativeImageEdit = selectedNativeImage
    ? edits.imageEdits[selectedNativeImage.id] ?? null
    : null;

  const selectedAddedText =
    selected?.kind === "addedText"
      ? edits.addedTexts.find((t) => t.id === selected.id) ?? null
      : null;
  const selectedAddedImage =
    selected?.kind === "addedImage"
      ? edits.addedImages.find((i) => i.id === selected.id) ?? null
      : null;
  const selectedAddedShape =
    selected?.kind === "addedShape"
      ? edits.addedShapes.find((s) => s.id === selected.id) ?? null
      : null;
  const selectedAddedAnnotation =
    selected?.kind === "addedAnnotation"
      ? edits.addedAnnotations.find((a) => a.id === selected.id) ?? null
      : null;

  return (
    <div className="editor-shell">
      {/* Top Toolbar */}
      <div className="editor-toolbar" role="toolbar" aria-label="PDF 編輯工具列">
        <div className="editor-toolbar-group">
          <EditorTooltipButton label="開啟其他 PDF" onClick={() => void openPdfDialog()}>
            <IconFolderOpen />
          </EditorTooltipButton>
          <EditorTooltipButton
            label={EDITOR_SHORTCUTS.saveAs.label}
            shortcut={EDITOR_SHORTCUTS.saveAs.shortcut}
            disabled={saving || docInfo.encrypted}
            onClick={() => void saveAsDialog()}
            className="editor-save-btn"
          >
            <IconSave />
          </EditorTooltipButton>
        </div>

        <div className="editor-toolbar-sep" />

        <div className="editor-toolbar-group">
          <EditorTooltipButton
            label={EDITOR_SHORTCUTS.select.label}
            shortcut={EDITOR_SHORTCUTS.select.shortcut}
            active={activeTool === "select"}
            onClick={() => setActiveTool("select")}
          >
            <IconSelect />
          </EditorTooltipButton>
          <EditorTooltipButton
            label={EDITOR_SHORTCUTS.text.label}
            shortcut={EDITOR_SHORTCUTS.text.shortcut}
            active={activeTool === "text"}
            onClick={() => setActiveTool("text")}
          >
            <IconText />
          </EditorTooltipButton>
          <EditorTooltipButton
            label={EDITOR_SHORTCUTS.image.label}
            shortcut={EDITOR_SHORTCUTS.image.shortcut}
            active={activeTool === "image"}
            onClick={() => setActiveTool("image")}
          >
            <IconImage />
          </EditorTooltipButton>
          <EditorTooltipButton
            label={EDITOR_SHORTCUTS.rect.label}
            shortcut={EDITOR_SHORTCUTS.rect.shortcut}
            active={activeTool === "rect"}
            onClick={() => setActiveTool("rect")}
          >
            <IconRect />
          </EditorTooltipButton>
          <EditorTooltipButton
            label={EDITOR_SHORTCUTS.line.label}
            shortcut={EDITOR_SHORTCUTS.line.shortcut}
            active={activeTool === "line"}
            onClick={() => setActiveTool("line")}
          >
            <IconLine />
          </EditorTooltipButton>
          <EditorTooltipButton
            label={EDITOR_SHORTCUTS.ellipse.label}
            shortcut={EDITOR_SHORTCUTS.ellipse.shortcut}
            active={activeTool === "ellipse"}
            onClick={() => setActiveTool("ellipse")}
          >
            <IconEllipse />
          </EditorTooltipButton>
          <EditorTooltipButton
            label={EDITOR_SHORTCUTS.annotation.label}
            shortcut={EDITOR_SHORTCUTS.annotation.shortcut}
            active={activeTool === "annotation"}
            onClick={() => setActiveTool("annotation")}
          >
            <IconAnnotation />
          </EditorTooltipButton>
        </div>

        <div className="editor-toolbar-sep" />

        <div className="editor-toolbar-group">
          <EditorTooltipButton
            label={EDITOR_SHORTCUTS.undo.label}
            shortcut={EDITOR_SHORTCUTS.undo.shortcut}
            disabled={undoStack.length === 0}
            onClick={() => undo()}
          >
            <IconUndo />
          </EditorTooltipButton>
          <EditorTooltipButton
            label={EDITOR_SHORTCUTS.redo.label}
            shortcut={EDITOR_SHORTCUTS.redo.shortcut}
            disabled={redoStack.length === 0}
            onClick={() => redo()}
          >
            <IconRedo />
          </EditorTooltipButton>
          <EditorTooltipButton
            label={EDITOR_SHORTCUTS.copy.label}
            shortcut={EDITOR_SHORTCUTS.copy.shortcut}
            disabled={!selected || selected.kind === "nativeText" || selected.kind === "nativeImage"}
            onClick={() => copySelected()}
          >
            <IconCopy />
          </EditorTooltipButton>
          <EditorTooltipButton
            label={EDITOR_SHORTCUTS.paste.label}
            shortcut={EDITOR_SHORTCUTS.paste.shortcut}
            disabled={!clipboard}
            onClick={() => pasteClipboard()}
          >
            <IconPaste />
          </EditorTooltipButton>
          <EditorTooltipButton
            label={EDITOR_SHORTCUTS.delete.label}
            shortcut={EDITOR_SHORTCUTS.delete.shortcut}
            disabled={!selected}
            onClick={() => deleteSelected()}
          >
            <IconTrash />
          </EditorTooltipButton>
        </div>

        <div className="editor-toolbar-sep" />

        <div className="editor-toolbar-group">
          <EditorTooltipButton
            label={EDITOR_SHORTCUTS.zoomOut.label}
            shortcut={EDITOR_SHORTCUTS.zoomOut.shortcut}
            disabled={zoom <= 0.5}
            onClick={() => setZoom(zoom - 0.15)}
          >
            <IconZoomOut />
          </EditorTooltipButton>
          <span className="editor-zoom-label">{Math.round(zoom * 100)}%</span>
          <EditorTooltipButton
            label={EDITOR_SHORTCUTS.zoomIn.label}
            shortcut={EDITOR_SHORTCUTS.zoomIn.shortcut}
            disabled={zoom >= 2.5}
            onClick={() => setZoom(zoom + 0.15)}
          >
            <IconZoomIn />
          </EditorTooltipButton>
        </div>

        <div className="editor-toolbar-spacer" />

        <div className="editor-toolbar-group">
          <span className="editor-filename" title={docInfo.path}>
            {docInfo.name}
          </span>
          <button type="button" className="btn btn-sm" onClick={() => void closeDocument()}>
            關閉文件
          </button>
        </div>
      </div>

      {/* Alerts */}
      {error && (
        <div className="alert-banner alert-error" role="alert">
          <span>{error}</span>
          <button type="button" className="btn-link" onClick={() => setError(null)}>
            關閉
          </button>
        </div>
      )}
      {docInfo.hasDigitalSignature && (
        <div className="alert-banner alert-warn" role="status">
          此 PDF 包含數位簽章。儲存任何修改將會使原有簽章失效。
        </div>
      )}
      {currentPageObj?.isScannedPage && (
        <div className="alert-banner alert-warn" role="status">
          第 {currentPage} 頁未偵測到可選取的原生文字，可能為掃描圖片頁；您仍可新增文字方塊、圖片、圖形或註解。
        </div>
      )}

      {/* Main 3-Column Workspace */}
      <div className="editor-body">
        {/* Left Page Navigation */}
        <aside className="editor-pages-pane" aria-label="頁面導覽">
          <div className="editor-pane-title">頁面 ({docInfo.pageCount})</div>
          <div className="editor-page-list">
            {Array.from({ length: docInfo.pageCount }, (_, idx) => idx + 1).map((p) => (
              <button
                key={p}
                type="button"
                className={`editor-page-btn ${p === currentPage ? "active" : ""}`}
                onClick={() => void setCurrentPage(p)}
              >
                第 {p} 頁
              </button>
            ))}
          </div>
        </aside>

        {/* Center Canvas Area */}
        <section className="editor-canvas-pane" aria-label="PDF 編輯畫布">
          {renderError && <div className="alert-banner alert-error">{renderError}</div>}
          <div
            className="editor-canvas-stage"
            style={{
              width: canvasSize.width,
              height: canvasSize.height,
              cursor: activeTool === "select" ? "default" : "crosshair",
            }}
          >
            <canvas ref={canvasRef} className="editor-pdf-canvas" />

            {/* Interactive Overlay */}
            <div
              ref={overlayRef}
              className="editor-overlay"
              onPointerDown={handleOverlayPointerDown}
            >
              {/* 1. Native Text Runs (double-click to edit inline directly on canvas) */}
              {currentPageObj?.textRuns.map((run) => {
                const edit = edits.textEdits[run.id];
                const isDeleted = edit?.deleted ?? false;
                const isSelected = selected?.kind === "nativeText" && selected.id === run.id;
                const isEditingInline = editingNativeTextId === run.id && !isDeleted;
                // Expand width to match PDF.js exact glyph-measured line span if available
                let boxX = run.x;
                let boxW = run.width;
                const matchedLine = pdfjsLines.find(
                  (l) =>
                    Math.abs(l.y - (run.y + run.fontSize * 0.22)) <= Math.max(6, run.fontSize * 0.65) &&
                    l.maxX >= run.x - 12 &&
                    l.minX <= run.x + run.width + 24,
                );
                if (matchedLine) {
                  const left = Math.min(boxX, matchedLine.minX);
                  const right = Math.max(boxX + boxW, matchedLine.maxX + 2);
                  boxX = left;
                  boxW = right - left;
                }
                const pos = pdfToCssRect(boxX, run.y, boxW, run.height);

                return (
                  <div
                    key={run.id}
                    className={`editor-hit-text ${isSelected ? "selected" : ""} ${
                      isEditingInline ? "editing" : ""
                    } ${edit && !isDeleted ? "modified" : ""} ${isDeleted ? "deleted" : ""}`}
                    style={{
                      ...pos,
                      ...(isEditingInline
                        ? {
                            top: pos.top - 2,
                            left: pos.left - 2,
                            width: pos.width + 6,
                            height: pos.height + 4,
                          }
                        : {}),
                      pointerEvents: activeTool === "select" ? "auto" : "none",
                    }}
                    title={
                      isDeleted
                        ? "已標記刪除（儲存時將從 PDF 內容移除）"
                        : "雙擊編輯文字"
                    }
                    onClick={(e) => {
                      e.stopPropagation();
                      setSelected({
                        kind: "nativeText",
                        id: run.id,
                        pageNumber: run.pageNumber,
                        opIndex: run.opIndex,
                      });
                    }}
                    onDoubleClick={(e) => {
                      if (isDeleted || activeTool !== "select") return;
                      e.stopPropagation();
                      setSelected({
                        kind: "nativeText",
                        id: run.id,
                        pageNumber: run.pageNumber,
                        opIndex: run.opIndex,
                      });
                      setEditingNativeTextId(run.id);
                    }}
                  >
                    {isEditingInline ? (
                      <input
                        type="text"
                        className="editor-native-inline-input"
                        autoFocus
                        value={edit ? edit.newText : run.text}
                        style={{
                          color: edit ? edit.color : run.color,
                          fontSize: `${Math.max(8, (edit ? edit.fontSize : run.fontSize) * scaleY)}px`,
                          fontFamily: resolveCssFontFamily(edit?.fontPath),
                        }}
                        onClick={(e) => e.stopPropagation()}
                        onPointerDown={(e) => e.stopPropagation()}
                        onChange={(e) => updateNativeText(run, { newText: e.target.value })}
                        onBlur={() => setEditingNativeTextId(null)}
                        onKeyDown={(e) => {
                          if (e.key === "Escape" || e.key === "Enter") {
                            e.stopPropagation();
                            setEditingNativeTextId(null);
                          }
                        }}
                      />
                    ) : (
                      edit &&
                      !isDeleted && (
                        <span
                          className="editor-modified-preview"
                          style={{
                            color: edit.color,
                            fontSize: `${Math.max(8, edit.fontSize * scaleY)}px`,
                            fontFamily: resolveCssFontFamily(edit.fontPath),
                          }}
                        >
                          {edit.newText}
                        </span>
                      )
                    )}
                  </div>
                );
              })}

              {/* 2. Native Image Objects */}
              {currentPageObj?.images.map((img) => {
                const edit = edits.imageEdits[img.id];
                const isDeleted = edit?.deleted ?? false;
                const isSelected = selected?.kind === "nativeImage" && selected.id === img.id;
                const pos = pdfToCssRect(
                  edit ? edit.x : img.x,
                  edit ? edit.y : img.y,
                  edit ? edit.width : img.width,
                  edit ? edit.height : img.height,
                );
                return (
                  <div
                    key={img.id}
                    className={`editor-hit-image ${isSelected ? "selected" : ""} ${
                      isDeleted ? "deleted" : ""
                    }`}
                    style={{
                      ...pos,
                      pointerEvents: activeTool === "select" ? "auto" : "none",
                    }}
                    title={`既有圖片 (${img.pixelWidth}×${img.pixelHeight})`}
                    onClick={(e) => {
                      e.stopPropagation();
                      setSelected({
                        kind: "nativeImage",
                        id: img.id,
                        pageNumber: img.pageNumber,
                        opIndex: img.opIndex,
                      });
                    }}
                  />
                );
              })}

              {/* 3. Added Shapes (SVG layer — draggable + live rubber-band preview) */}
              <svg
                className="editor-shapes-svg"
                width={canvasSize.width}
                height={canvasSize.height}
              >
                {pageAddedShapes.map((sh) => {
                  const isDraggingThis = dragState?.kind === "addedShape" && dragState.id === sh.id;
                  const isTransforming =
                    transformState?.kind === "addedShape" && transformState.id === sh.id;
                  const drawX = isTransforming
                    ? transformState.curX
                    : isDraggingThis
                      ? sh.x + dragState.dx
                      : sh.x;
                  const drawY = isTransforming
                    ? transformState.curY
                    : isDraggingThis
                      ? sh.y + dragState.dy
                      : sh.y;
                  const drawW = isTransforming ? transformState.curW : sh.width;
                  const drawH = isTransforming ? transformState.curH : sh.height;
                  const drawRot = isTransforming ? transformState.curRot : sh.rotation;
                  const isSelected = selected?.kind === "addedShape" && selected.id === sh.id;

                  const onShapePointerDown = (e: React.PointerEvent) => {
                    if (activeTool !== "select") return;
                    e.stopPropagation();
                    e.preventDefault();
                    setSelected({ kind: "addedShape", id: sh.id });
                    setDragState({
                      kind: "addedShape",
                      id: sh.id,
                      startClientX: e.clientX,
                      startClientY: e.clientY,
                      origX: sh.x,
                      origY: sh.y,
                      dx: 0,
                      dy: 0,
                    });
                  };

                  const commonProps = {
                    stroke: sh.strokeColor,
                    strokeWidth: Math.max(1.5, sh.strokeWidth * scaleX),
                    fill: sh.fillColor ?? "none",
                    style: {
                      cursor: activeTool === "select" ? "move" : "crosshair",
                      pointerEvents: (activeTool === "select" ? "all" : "none") as React.CSSProperties["pointerEvents"],
                    },
                    onPointerDown: onShapePointerDown,
                  };

                  if (sh.kind === "line") {
                    const x1 = drawX * scaleX;
                    const y1 = (pdfHeight - drawY) * scaleY;
                    const x2 = (drawX + drawW) * scaleX;
                    const y2 = (pdfHeight - (drawY + drawH)) * scaleY;
                    const cx = (x1 + x2) / 2;
                    const cy = (y1 + y2) / 2;
                    return (
                      <g
                        key={sh.id}
                        transform={drawRot ? `rotate(${drawRot} ${cx} ${cy})` : undefined}
                      >
                        {/* Invisible wider hit target for easy dragging of thin lines */}
                        <line
                          x1={x1}
                          y1={y1}
                          x2={x2}
                          y2={y2}
                          stroke="transparent"
                          strokeWidth={12}
                          style={commonProps.style}
                          onPointerDown={onShapePointerDown}
                        />
                        <line x1={x1} y1={y1} x2={x2} y2={y2} {...commonProps} />
                        {isSelected && (
                          <>
                            <circle cx={x1} cy={y1} r={4} fill="#2563EB" pointerEvents="none" />
                            <circle cx={x2} cy={y2} r={4} fill="#2563EB" pointerEvents="none" />
                          </>
                        )}
                      </g>
                    );
                  }

                  const pos = pdfToCssRect(drawX, drawY, drawW, drawH);
                  const cx = pos.left + pos.width / 2;
                  const cy = pos.top + pos.height / 2;
                  return (
                    <g
                      key={sh.id}
                      transform={drawRot ? `rotate(${drawRot} ${cx} ${cy})` : undefined}
                    >
                      {sh.kind === "rect" && (
                        <rect
                          x={pos.left}
                          y={pos.top}
                          width={pos.width}
                          height={pos.height}
                          {...commonProps}
                        />
                      )}
                      {sh.kind === "ellipse" && (
                        <ellipse
                          cx={pos.left + pos.width / 2}
                          cy={pos.top + pos.height / 2}
                          rx={pos.width / 2}
                          ry={pos.height / 2}
                          {...commonProps}
                        />
                      )}
                      {isSelected && (
                        <rect
                          x={pos.left - 2}
                          y={pos.top - 2}
                          width={pos.width + 4}
                          height={pos.height + 4}
                          fill="none"
                          stroke="#2563EB"
                          strokeDasharray="4 2"
                          strokeWidth={1.5}
                          pointerEvents="none"
                        />
                      )}
                    </g>
                  );
                })}

                {/* Live rubber-band preview while drawing shape/line */}
                {drawShapeState && (() => {
                  const { kind, startX, startY, curX, curY } = drawShapeState;
                  if (kind === "line") {
                    return (
                      <line
                        x1={startX * scaleX}
                        y1={(pdfHeight - startY) * scaleY}
                        x2={curX * scaleX}
                        y2={(pdfHeight - curY) * scaleY}
                        stroke="#2563EB"
                        strokeWidth={2}
                        strokeDasharray="4 2"
                        pointerEvents="none"
                      />
                    );
                  }
                  const minX = Math.min(startX, curX);
                  const minY = Math.min(startY, curY);
                  const w = Math.abs(curX - startX);
                  const h = Math.abs(curY - startY);
                  const pos = pdfToCssRect(minX, minY, w, h);
                  if (kind === "ellipse") {
                    return (
                      <ellipse
                        cx={pos.left + pos.width / 2}
                        cy={pos.top + pos.height / 2}
                        rx={pos.width / 2}
                        ry={pos.height / 2}
                        stroke="#2563EB"
                        strokeWidth={1.5}
                        strokeDasharray="4 2"
                        fill="rgba(37, 99, 235, 0.08)"
                        pointerEvents="none"
                      />
                    );
                  }
                  return (
                    <rect
                      x={pos.left}
                      y={pos.top}
                      width={pos.width}
                      height={pos.height}
                      stroke="#2563EB"
                      strokeWidth={1.5}
                      strokeDasharray="4 2"
                      fill="rgba(37, 99, 235, 0.08)"
                      pointerEvents="none"
                    />
                  );
                })()}
              </svg>

              {/* 4. Added Images (real image preview + draggable + resize/rotate + non-destructive crop bars) */}
              {pageAddedImages.map((img) => {
                const isDraggingThis = dragState?.kind === "addedImage" && dragState.id === img.id;
                const isTransforming =
                  transformState?.kind === "addedImage" && transformState.id === img.id;
                const isCroppingThis = croppingImageId === img.id;
                const activeCrop =
                  cropDragState && cropDragState.id === img.id
                    ? cropDragState.cur
                    : {
                        top: img.cropTop,
                        right: img.cropRight,
                        bottom: img.cropBottom,
                        left: img.cropLeft,
                      };
                const drawX = isTransforming
                  ? transformState.curX
                  : isDraggingThis
                    ? img.x + dragState.dx
                    : img.x;
                const drawY = isTransforming
                  ? transformState.curY
                  : isDraggingThis
                    ? img.y + dragState.dy
                    : img.y;
                const drawW = isTransforming ? transformState.curW : img.width;
                const drawH = isTransforming ? transformState.curH : img.height;
                const drawRot = isTransforming ? transformState.curRot : img.rotation;
                const pos = pdfToCssRect(drawX, drawY, drawW, drawH);
                const isSelected = selected?.kind === "addedImage" && selected.id === img.id;

                const startCropDrag = (
                  e: React.PointerEvent,
                  edge: "top" | "bottom" | "left" | "right",
                ) => {
                  e.stopPropagation();
                  e.preventDefault();
                  setCropDragState({
                    id: img.id,
                    edge,
                    startClientX: e.clientX,
                    startClientY: e.clientY,
                    imgW: drawW,
                    imgH: drawH,
                    orig: activeCrop,
                    cur: activeCrop,
                  });
                };

                return (
                  <div
                    key={img.id}
                    className={`editor-added-image ${isDraggingThis ? "dragging" : ""}`}
                    style={{
                      ...pos,
                      transform: drawRot ? `rotate(${drawRot}deg)` : undefined,
                      pointerEvents: activeTool === "select" ? "auto" : "none",
                    }}
                    onPointerDown={(e) => {
                      if (activeTool !== "select") return;
                      e.stopPropagation();
                      e.preventDefault();
                      setSelected({ kind: "addedImage", id: img.id });
                      if (isCroppingThis) return;
                      setDragState({
                        kind: "addedImage",
                        id: img.id,
                        startClientX: e.clientX,
                        startClientY: e.clientY,
                        origX: img.x,
                        origY: img.y,
                        dx: 0,
                        dy: 0,
                      });
                    }}
                  >
                    <img
                      src={img.previewDataUrl}
                      alt={img.previewName}
                      draggable={false}
                      className="editor-added-image-el"
                      style={{
                        clipPath: `inset(${activeCrop.top * 100}% ${activeCrop.right * 100}% ${activeCrop.bottom * 100}% ${activeCrop.left * 100}%)`,
                      }}
                    />
                    {isSelected && activeTool === "select" && (
                      <div
                        className="editor-crop-frame"
                        style={{
                          top: `${activeCrop.top * 100}%`,
                          right: `${activeCrop.right * 100}%`,
                          bottom: `${activeCrop.bottom * 100}%`,
                          left: `${activeCrop.left * 100}%`,
                        }}
                      >
                        {!isCroppingThis &&
                          renderTransformHandles(
                            "addedImage",
                            img.id,
                            drawX,
                            drawY,
                            drawW,
                            drawH,
                            drawRot,
                          )}
                        {isCroppingThis && (
                          <>
                            <div
                              className="editor-crop-bar editor-crop-bar-top"
                              style={{ top: 0 }}
                              title="拖曳裁剪上緣"
                              onPointerDown={(e) => startCropDrag(e, "top")}
                            />
                            <div
                              className="editor-crop-bar editor-crop-bar-bottom"
                              style={{ bottom: 0 }}
                              title="拖曳裁剪下緣"
                              onPointerDown={(e) => startCropDrag(e, "bottom")}
                            />
                            <div
                              className="editor-crop-bar editor-crop-bar-left"
                              style={{ left: 0 }}
                              title="拖曳裁剪左緣"
                              onPointerDown={(e) => startCropDrag(e, "left")}
                            />
                            <div
                              className="editor-crop-bar editor-crop-bar-right"
                              style={{ right: 0 }}
                              title="拖曳裁剪右緣"
                              onPointerDown={(e) => startCropDrag(e, "right")}
                            />
                          </>
                        )}
                      </div>
                    )}
                  </div>
                );
              })}

              {/* 5. Added Text Boxes (draggable + direct inline editing + resize/rotate handles) */}
              {pageAddedTexts.map((tb) => {
                const isDraggingThis = dragState?.kind === "addedText" && dragState.id === tb.id;
                const isTransforming =
                  transformState?.kind === "addedText" && transformState.id === tb.id;
                const drawX = isTransforming
                  ? transformState.curX
                  : isDraggingThis
                    ? tb.x + dragState.dx
                    : tb.x;
                const drawY = isTransforming
                  ? transformState.curY
                  : isDraggingThis
                    ? tb.y + dragState.dy
                    : tb.y;
                const drawW = isTransforming ? transformState.curW : tb.width;
                const drawH = isTransforming ? transformState.curH : tb.height;
                const drawRot = isTransforming ? transformState.curRot : tb.rotation;
                const pos = pdfToCssRect(drawX, drawY, drawW, drawH);
                const isSelected = selected?.kind === "addedText" && selected.id === tb.id;
                const isEditingInline = editingTextId === tb.id;

                return (
                  <div
                    key={tb.id}
                    className={`editor-added-text ${isSelected ? "selected" : ""} ${
                      isDraggingThis ? "dragging" : ""
                    }`}
                    style={{
                      ...pos,
                      color: tb.color,
                      fontSize: `${Math.max(8, tb.fontSize * scaleY)}px`,
                      fontFamily: resolveCssFontFamily(tb.fontPath),
                      textAlign: tb.align,
                      transform: drawRot ? `rotate(${drawRot}deg)` : undefined,
                      pointerEvents: activeTool === "select" ? "auto" : "none",
                    }}
                    onClick={(e) => e.stopPropagation()}
                    onDoubleClick={(e) => {
                      e.stopPropagation();
                      setSelected({ kind: "addedText", id: tb.id });
                      setEditingTextId(tb.id);
                    }}
                    onPointerDown={(e) => {
                      if (isEditingInline || activeTool !== "select") return;
                      e.stopPropagation();
                      e.preventDefault();
                      setSelected({ kind: "addedText", id: tb.id });
                      setDragState({
                        kind: "addedText",
                        id: tb.id,
                        startClientX: e.clientX,
                        startClientY: e.clientY,
                        origX: tb.x,
                        origY: tb.y,
                        dx: 0,
                        dy: 0,
                      });
                    }}
                  >
                    {isEditingInline ? (
                      <textarea
                        className="editor-inline-textarea"
                        autoFocus
                        value={tb.text}
                        style={{
                          color: tb.color,
                          fontSize: `${Math.max(8, tb.fontSize * scaleY)}px`,
                          fontFamily: resolveCssFontFamily(tb.fontPath),
                          textAlign: tb.align,
                        }}
                        onClick={(e) => e.stopPropagation()}
                        onPointerDown={(e) => e.stopPropagation()}
                        onChange={(e) => updateAddedText(tb.id, { text: e.target.value })}
                        onBlur={() => setEditingTextId(null)}
                        onKeyDown={(e) => {
                          if (e.key === "Escape") {
                            e.stopPropagation();
                            setEditingTextId(null);
                          }
                        }}
                      />
                    ) : (
                      tb.text
                    )}
                    {isSelected &&
                      !isEditingInline &&
                      activeTool === "select" &&
                      renderTransformHandles("addedText", tb.id, drawX, drawY, drawW, drawH, drawRot)}
                  </div>
                );
              })}

              {/* 6. Added Annotations (draggable + direct inline editing + resize/rotate handles) */}
              {pageAddedAnnotations.map((an) => {
                const isDraggingThis =
                  dragState?.kind === "addedAnnotation" && dragState.id === an.id;
                const isTransforming =
                  transformState?.kind === "addedAnnotation" && transformState.id === an.id;
                const drawX = isTransforming
                  ? transformState.curX
                  : isDraggingThis
                    ? an.x + dragState.dx
                    : an.x;
                const drawY = isTransforming
                  ? transformState.curY
                  : isDraggingThis
                    ? an.y + dragState.dy
                    : an.y;
                const drawW = isTransforming ? transformState.curW : an.width;
                const drawH = isTransforming ? transformState.curH : an.height;
                const drawRot = isTransforming ? transformState.curRot : an.rotation;
                const pos = pdfToCssRect(drawX, drawY, drawW, drawH);
                const isSelected = selected?.kind === "addedAnnotation" && selected.id === an.id;
                const isEditingInline = editingAnnotId === an.id;

                return (
                  <div
                    key={an.id}
                    className={`editor-added-annot ${isSelected ? "selected" : ""} ${
                      isDraggingThis ? "dragging" : ""
                    }`}
                    style={{
                      ...pos,
                      borderColor: an.color,
                      backgroundColor:
                        an.kind === "highlight" ? `${an.color}55` : `${an.color}22`,
                      transform: drawRot ? `rotate(${drawRot}deg)` : undefined,
                      pointerEvents: activeTool === "select" ? "auto" : "none",
                    }}
                    title={`註解：${an.contents}`}
                    onClick={(e) => e.stopPropagation()}
                    onDoubleClick={(e) => {
                      if (activeTool !== "select") return;
                      e.stopPropagation();
                      setSelected({ kind: "addedAnnotation", id: an.id });
                      setEditingAnnotId(an.id);
                    }}
                    onPointerDown={(e) => {
                      if (activeTool !== "select" || isEditingInline) return;
                      e.stopPropagation();
                      e.preventDefault();
                      setSelected({ kind: "addedAnnotation", id: an.id });
                      setDragState({
                        kind: "addedAnnotation",
                        id: an.id,
                        startClientX: e.clientX,
                        startClientY: e.clientY,
                        origX: an.x,
                        origY: an.y,
                        dx: 0,
                        dy: 0,
                      });
                    }}
                  >
                    {isEditingInline ? (
                      <textarea
                        className="editor-inline-textarea"
                        autoFocus
                        value={an.contents}
                        onClick={(e) => e.stopPropagation()}
                        onPointerDown={(e) => e.stopPropagation()}
                        onChange={(e) =>
                          updateAddedAnnotation(an.id, { contents: e.target.value })
                        }
                        onBlur={() => setEditingAnnotId(null)}
                        onKeyDown={(e) => {
                          if (e.key === "Escape") {
                            e.stopPropagation();
                            setEditingAnnotId(null);
                          }
                        }}
                      />
                    ) : (
                      <span>{an.contents}</span>
                    )}
                    {isSelected &&
                      !isEditingInline &&
                      activeTool === "select" &&
                      renderTransformHandles(
                        "addedAnnotation",
                        an.id,
                        drawX,
                        drawY,
                        drawW,
                        drawH,
                        drawRot,
                      )}
                  </div>
                );
              })}

              {/* 7. Selected Shape Transform Box (2-node + top-mid rotate for line; 4-corner + rotate for rect/ellipse) */}
              {selectedAddedShape &&
                selectedAddedShape.pageNumber === currentPage &&
                activeTool === "select" &&
                (() => {
                  const sh = selectedAddedShape;
                  const isDraggingThis =
                    dragState?.kind === "addedShape" && dragState.id === sh.id;
                  const isTransforming =
                    transformState?.kind === "addedShape" && transformState.id === sh.id;
                  const drawX = isTransforming
                    ? transformState.curX
                    : isDraggingThis
                      ? sh.x + dragState.dx
                      : sh.x;
                  const drawY = isTransforming
                    ? transformState.curY
                    : isDraggingThis
                      ? sh.y + dragState.dy
                      : sh.y;
                  const drawW = isTransforming ? transformState.curW : sh.width;
                  const drawH = isTransforming ? transformState.curH : sh.height;
                  const drawRot = isTransforming ? transformState.curRot : sh.rotation;

                  if (sh.kind === "line") {
                    const x1 = drawX * scaleX;
                    const y1 = (pdfHeight - drawY) * scaleY;
                    const x2 = (drawX + drawW) * scaleX;
                    const y2 = (pdfHeight - (drawY + drawH)) * scaleY;
                    const cx = (x1 + x2) / 2;
                    const cy = (y1 + y2) / 2;
                    const rad = (drawRot * Math.PI) / 180;
                    const cos = Math.cos(rad);
                    const sin = Math.sin(rad);
                    const rotScreen = (px: number, py: number) => ({
                      x: cx + (px - cx) * cos - (py - cy) * sin,
                      y: cy + (px - cx) * sin + (py - cy) * cos,
                    });
                    const p1 = rotScreen(x1, y1);
                    const p2 = rotScreen(x2, y2);
                    // Rotation handle: 22px above midpoint perpendicular to the line
                    const rotHandle = rotScreen(cx, cy - 22);

                    return (
                      <>
                        <div
                          className="editor-handle"
                          style={{
                            left: p1.x - 5,
                            top: p1.y - 5,
                            borderRadius: "50%",
                            cursor: "move",
                          }}
                          title="拖曳調整起點"
                          onPointerDown={(e) =>
                            startTransform(e, "line-start", "addedShape", sh.id, drawX, drawY, drawW, drawH, drawRot, { cx, cy })
                          }
                        />
                        <div
                          className="editor-handle"
                          style={{
                            left: p2.x - 5,
                            top: p2.y - 5,
                            borderRadius: "50%",
                            cursor: "move",
                          }}
                          title="拖曳調整終點"
                          onPointerDown={(e) =>
                            startTransform(e, "line-end", "addedShape", sh.id, drawX, drawY, drawW, drawH, drawRot, { cx, cy })
                          }
                        />
                        <div
                          className="editor-handle editor-handle-rotate"
                          style={{
                            left: rotHandle.x,
                            top: rotHandle.y - 5,
                          }}
                          title="以直線中心旋轉"
                          onPointerDown={(e) =>
                            startTransform(e, "rotate", "addedShape", sh.id, drawX, drawY, drawW, drawH, drawRot, { cx, cy })
                          }
                        />
                      </>
                    );
                  }

                  const bx = drawW >= 0 ? drawX : drawX + drawW;
                  const by = drawH >= 0 ? drawY : drawY + drawH;
                  const pos = pdfToCssRect(bx, by, Math.max(12, Math.abs(drawW)), Math.max(12, Math.abs(drawH)));
                  return (
                    <div
                      className="editor-shape-transform-box"
                      style={{
                        ...pos,
                        transform: drawRot ? `rotate(${drawRot}deg)` : undefined,
                      }}
                    >
                      {renderTransformHandles(
                        "addedShape",
                        sh.id,
                        drawX,
                        drawY,
                        drawW,
                        drawH,
                        drawRot,
                      )}
                    </div>
                  );
                })()}
            </div>
          </div>
        </section>

        {/* Right Properties Panel */}
        <aside className="editor-props-pane" aria-label="物件屬性">
          <div className="editor-pane-title">屬性</div>

          {!selected && (
            <div className="editor-props-empty">
              <p>請在畫面上點擊既有文字、圖片或新增物件以檢視與編輯屬性。</p>
              <p className="text-muted">
                目前工具：
                <strong>
                  {activeTool === "select"
                    ? "選取工具"
                    : activeTool === "text"
                      ? "新增文字（點擊頁面放置）"
                      : activeTool === "image"
                        ? "插入圖片（點擊頁面選擇圖片）"
                        : activeTool === "annotation"
                          ? "新增註解（點擊頁面放置）"
                          : "新增圖形（點擊頁面放置）"}
                </strong>
              </p>
              <div className="editor-font-actions">
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() => void importFontDialog()}
                >
                  匯入字型 (.ttf / .otf)
                </button>
                <span className="text-muted">
                  已偵測 {fonts.length} 款可用本機／匯入字型
                </span>
              </div>
            </div>
          )}

          {/* Native Text Run Properties */}
          {selectedNativeText && (
            <div className="editor-props-form">
              <div className="editor-prop-badge">PDF 原生既有文字</div>
              <div className="editor-prop-meta">
                原字型：{selectedNativeText.fontName}
                {selectedNativeText.isSubsetFont ? "（子集字型）" : ""}
              </div>
              {selectedNativeText.editabilityNote && (
                <div className="editor-prop-note">{selectedNativeText.editabilityNote}</div>
              )}

              <label className="editor-field">
                <span>文字內容</span>
                <textarea
                  rows={3}
                  value={selectedNativeTextEdit ? selectedNativeTextEdit.newText : selectedNativeText.text}
                  disabled={selectedNativeTextEdit?.deleted}
                  onChange={(e) =>
                    updateNativeText(selectedNativeText, { newText: e.target.value })
                  }
                />
              </label>

              {selectedNativeTextEdit &&
                !selectedNativeTextEdit.deleted &&
                selectedNativeTextEdit.newText.length > selectedNativeText.text.length + 4 && (
                  <div className="editor-prop-warn">
                    提醒：修改後的文字長度明顯超過原文字範圍，可能會與鄰近物件重疊，建議微調字級。
                  </div>
                )}

              <label className="editor-field">
                <span>字型（修改含中文／日文時自動嵌入所選字型）</span>
                <select
                  value={selectedNativeTextEdit?.fontPath ?? ""}
                  onChange={(e) =>
                    updateNativeText(selectedNativeText, {
                      fontPath: e.target.value || null,
                    })
                  }
                >
                  <option value="">保留原字型（僅限純英數且非子集）</option>
                  {fonts
                    .filter((f) => f.embeddingAllowed)
                    .map((f) => (
                      <option key={f.id} value={f.path}>
                        {f.family} {f.source === "imported" ? "[匯入]" : ""}{" "}
                        {f.supportsCjk ? "(支援中日文)" : ""}
                      </option>
                    ))}
                </select>
              </label>

              <div className="editor-field-row">
                <label className="editor-field">
                  <span>字級 (pt)</span>
                  <input
                    type="number"
                    min={4}
                    max={144}
                    step={0.5}
                    value={selectedNativeTextEdit ? selectedNativeTextEdit.fontSize : selectedNativeText.fontSize}
                    onChange={(e) =>
                      updateNativeText(selectedNativeText, {
                        fontSize: Math.max(4, Number(e.target.value) || 12),
                      })
                    }
                  />
                </label>
                <label className="editor-field">
                  <span>顏色</span>
                  <input
                    type="color"
                    value={selectedNativeTextEdit ? selectedNativeTextEdit.color : selectedNativeText.color}
                    onChange={(e) =>
                      updateNativeText(selectedNativeText, { color: e.target.value })
                    }
                  />
                </label>
              </div>

              <button
                type="button"
                className="btn btn-danger-solid btn-sm"
                onClick={() => deleteNativeText(selectedNativeText)}
              >
                刪除既有文字
              </button>
            </div>
          )}

          {/* Native Image Properties */}
          {selectedNativeImage && (
            <div className="editor-props-form">
              <div className="editor-prop-badge">PDF 既有圖片物件</div>
              <div className="editor-prop-meta">
                資源：{selectedNativeImage.xobjectName} ({selectedNativeImage.pixelWidth} ×{" "}
                {selectedNativeImage.pixelHeight} px)
              </div>
              <div className="editor-prop-note">
                支援調整位置、縮放尺寸或刪除；若需替換圖片，請刪除此圖片後使用「插入圖片」加入新圖。
              </div>
              <div className="editor-field-row">
                <label className="editor-field">
                  <span>X (pt)</span>
                  <input
                    type="number"
                    value={Math.round(selectedNativeImageEdit ? selectedNativeImageEdit.x : selectedNativeImage.x)}
                    onChange={(e) =>
                      updateNativeImage(selectedNativeImage, { x: Number(e.target.value) || 0 })
                    }
                  />
                </label>
                <label className="editor-field">
                  <span>Y (pt)</span>
                  <input
                    type="number"
                    value={Math.round(selectedNativeImageEdit ? selectedNativeImageEdit.y : selectedNativeImage.y)}
                    onChange={(e) =>
                      updateNativeImage(selectedNativeImage, { y: Number(e.target.value) || 0 })
                    }
                  />
                </label>
              </div>
              <div className="editor-field-row">
                <label className="editor-field">
                  <span>寬度 (pt)</span>
                  <input
                    type="number"
                    min={8}
                    value={Math.round(
                      selectedNativeImageEdit ? selectedNativeImageEdit.width : selectedNativeImage.width,
                    )}
                    onChange={(e) =>
                      updateNativeImage(selectedNativeImage, {
                        width: Math.max(8, Number(e.target.value) || 8),
                      })
                    }
                  />
                </label>
                <label className="editor-field">
                  <span>高度 (pt)</span>
                  <input
                    type="number"
                    min={8}
                    value={Math.round(
                      selectedNativeImageEdit ? selectedNativeImageEdit.height : selectedNativeImage.height,
                    )}
                    onChange={(e) =>
                      updateNativeImage(selectedNativeImage, {
                        height: Math.max(8, Number(e.target.value) || 8),
                      })
                    }
                  />
                </label>
              </div>
              <button
                type="button"
                className="btn btn-danger-solid btn-sm"
                onClick={() => deleteNativeImage(selectedNativeImage)}
              >
                刪除圖片
              </button>
            </div>
          )}

          {/* Added Text Box Properties */}
          {selectedAddedText && (
            <div className="editor-props-form">
              <div className="editor-prop-badge">新增文字方塊</div>
              <label className="editor-field">
                <span>文字內容</span>
                <textarea
                  rows={3}
                  value={selectedAddedText.text}
                  onChange={(e) => updateAddedText(selectedAddedText.id, { text: e.target.value })}
                />
              </label>
              <label className="editor-field">
                <span>字型</span>
                <select
                  value={selectedAddedText.fontPath ?? ""}
                  onChange={(e) =>
                    updateAddedText(selectedAddedText.id, { fontPath: e.target.value || null })
                  }
                >
                  <option value="">標準 Helvetica（僅限英數）</option>
                  {fonts
                    .filter((f) => f.embeddingAllowed)
                    .map((f) => (
                      <option key={f.id} value={f.path}>
                        {f.family} {f.source === "imported" ? "[匯入]" : ""}{" "}
                        {f.supportsCjk ? "(支援中日文)" : ""}
                      </option>
                    ))}
                </select>
              </label>
              <div className="editor-field-row">
                <label className="editor-field">
                  <span>字級 (pt)</span>
                  <input
                    type="number"
                    min={6}
                    max={144}
                    value={selectedAddedText.fontSize}
                    onChange={(e) =>
                      updateAddedText(selectedAddedText.id, {
                        fontSize: Math.max(6, Number(e.target.value) || 12),
                      })
                    }
                  />
                </label>
                <label className="editor-field">
                  <span>顏色</span>
                  <input
                    type="color"
                    value={selectedAddedText.color}
                    onChange={(e) =>
                      updateAddedText(selectedAddedText.id, { color: e.target.value })
                    }
                  />
                </label>
              </div>
              <label className="editor-field">
                <span>對齊方式</span>
                <select
                  value={selectedAddedText.align}
                  onChange={(e) =>
                    updateAddedText(selectedAddedText.id, {
                      align: e.target.value as "left" | "center" | "right",
                    })
                  }
                >
                  <option value="left">靠左對齊</option>
                  <option value="center">置中對齊</option>
                  <option value="right">靠右對齊</option>
                </select>
              </label>
              <div className="editor-field-row">
                <label className="editor-field">
                  <span>X (pt)</span>
                  <input
                    type="number"
                    value={Math.round(selectedAddedText.x)}
                    onChange={(e) =>
                      updateAddedText(selectedAddedText.id, { x: Number(e.target.value) || 0 })
                    }
                  />
                </label>
                <label className="editor-field">
                  <span>Y (pt)</span>
                  <input
                    type="number"
                    value={Math.round(selectedAddedText.y)}
                    onChange={(e) =>
                      updateAddedText(selectedAddedText.id, { y: Number(e.target.value) || 0 })
                    }
                  />
                </label>
              </div>
              <div className="editor-field-row">
                <label className="editor-field">
                  <span>寬度</span>
                  <input
                    type="number"
                    min={20}
                    value={Math.round(selectedAddedText.width)}
                    onChange={(e) =>
                      updateAddedText(selectedAddedText.id, {
                        width: Math.max(20, Number(e.target.value) || 20),
                      })
                    }
                  />
                </label>
                <label className="editor-field">
                  <span>高度</span>
                  <input
                    type="number"
                    min={16}
                    value={Math.round(selectedAddedText.height)}
                    onChange={(e) =>
                      updateAddedText(selectedAddedText.id, {
                        height: Math.max(16, Number(e.target.value) || 16),
                      })
                    }
                  />
                </label>
              </div>
              <button
                type="button"
                className="btn btn-danger-solid btn-sm"
                onClick={() => deleteSelected()}
              >
                刪除文字方塊
              </button>
            </div>
          )}

          {/* Added Image Properties */}
          {selectedAddedImage && (
            <div className="editor-props-form">
              <div className="editor-prop-badge">新增圖片</div>
              <div className="editor-prop-meta">{selectedAddedImage.previewName}</div>
              <div className="editor-field-row">
                <label className="editor-field">
                  <span>X (pt)</span>
                  <input
                    type="number"
                    value={Math.round(selectedAddedImage.x)}
                    onChange={(e) =>
                      updateAddedImage(selectedAddedImage.id, { x: Number(e.target.value) || 0 })
                    }
                  />
                </label>
                <label className="editor-field">
                  <span>Y (pt)</span>
                  <input
                    type="number"
                    value={Math.round(selectedAddedImage.y)}
                    onChange={(e) =>
                      updateAddedImage(selectedAddedImage.id, { y: Number(e.target.value) || 0 })
                    }
                  />
                </label>
              </div>
              <div className="editor-field-row">
                <label className="editor-field">
                  <span>寬度</span>
                  <input
                    type="number"
                    min={10}
                    value={Math.round(selectedAddedImage.width)}
                    onChange={(e) =>
                      updateAddedImage(selectedAddedImage.id, {
                        width: Math.max(10, Number(e.target.value) || 10),
                      })
                    }
                  />
                </label>
                <label className="editor-field">
                  <span>高度</span>
                  <input
                    type="number"
                    min={10}
                    value={Math.round(selectedAddedImage.height)}
                    onChange={(e) =>
                      updateAddedImage(selectedAddedImage.id, {
                        height: Math.max(10, Number(e.target.value) || 10),
                      })
                    }
                  />
                </label>
              </div>
              <div className="editor-field-row">
                <button
                  type="button"
                  className={`btn btn-sm ${croppingImageId === selectedAddedImage.id ? "btn-primary" : ""}`}
                  onClick={() =>
                    setCroppingImageId((prev) =>
                      prev === selectedAddedImage.id ? null : selectedAddedImage.id,
                    )
                  }
                >
                  {croppingImageId === selectedAddedImage.id ? "完成裁剪" : "裁剪圖片"}
                </button>
                <button
                  type="button"
                  className="btn btn-sm"
                  disabled={
                    selectedAddedImage.cropTop === 0 &&
                    selectedAddedImage.cropRight === 0 &&
                    selectedAddedImage.cropBottom === 0 &&
                    selectedAddedImage.cropLeft === 0
                  }
                  onClick={() =>
                    updateAddedImage(selectedAddedImage.id, {
                      cropTop: 0,
                      cropRight: 0,
                      cropBottom: 0,
                      cropLeft: 0,
                    })
                  }
                >
                  重設裁剪
                </button>
              </div>
              <button
                type="button"
                className="btn btn-danger-solid btn-sm"
                onClick={() => deleteSelected()}
              >
                刪除圖片
              </button>
            </div>
          )}

          {/* Added Shape Properties */}
          {selectedAddedShape && (
            <div className="editor-props-form">
              <div className="editor-prop-badge">
                基本圖形（
                {selectedAddedShape.kind === "rect"
                  ? "矩形"
                  : selectedAddedShape.kind === "line"
                    ? "直線"
                    : "橢圓"}
                ）
              </div>
              <div className="editor-field-row">
                <label className="editor-field">
                  <span>線條顏色</span>
                  <input
                    type="color"
                    value={selectedAddedShape.strokeColor}
                    onChange={(e) =>
                      updateAddedShape(selectedAddedShape.id, { strokeColor: e.target.value })
                    }
                  />
                </label>
                <label className="editor-field">
                  <span>線條粗細</span>
                  <input
                    type="number"
                    min={0.5}
                    max={20}
                    step={0.5}
                    value={selectedAddedShape.strokeWidth}
                    onChange={(e) =>
                      updateAddedShape(selectedAddedShape.id, {
                        strokeWidth: Math.max(0.5, Number(e.target.value) || 1),
                      })
                    }
                  />
                </label>
              </div>
              {selectedAddedShape.kind !== "line" && (
                <label className="editor-field">
                  <span>填滿顏色</span>
                  <div className="editor-field-row">
                    <input
                      type="checkbox"
                      checked={selectedAddedShape.fillColor !== null}
                      onChange={(e) =>
                        updateAddedShape(selectedAddedShape.id, {
                          fillColor: e.target.checked ? "#DBEAFE" : null,
                        })
                      }
                    />
                    {selectedAddedShape.fillColor !== null && (
                      <input
                        type="color"
                        value={selectedAddedShape.fillColor}
                        onChange={(e) =>
                          updateAddedShape(selectedAddedShape.id, { fillColor: e.target.value })
                        }
                      />
                    )}
                  </div>
                </label>
              )}
              <div className="editor-field-row">
                <label className="editor-field">
                  <span>X (pt)</span>
                  <input
                    type="number"
                    value={Math.round(selectedAddedShape.x)}
                    onChange={(e) =>
                      updateAddedShape(selectedAddedShape.id, { x: Number(e.target.value) || 0 })
                    }
                  />
                </label>
                <label className="editor-field">
                  <span>Y (pt)</span>
                  <input
                    type="number"
                    value={Math.round(selectedAddedShape.y)}
                    onChange={(e) =>
                      updateAddedShape(selectedAddedShape.id, { y: Number(e.target.value) || 0 })
                    }
                  />
                </label>
              </div>
              <div className="editor-field-row">
                <label className="editor-field">
                  <span>寬度</span>
                  <input
                    type="number"
                    min={4}
                    value={Math.round(selectedAddedShape.width)}
                    onChange={(e) =>
                      updateAddedShape(selectedAddedShape.id, {
                        width: Math.max(4, Number(e.target.value) || 4),
                      })
                    }
                  />
                </label>
                <label className="editor-field">
                  <span>高度</span>
                  <input
                    type="number"
                    min={4}
                    value={Math.round(selectedAddedShape.height)}
                    onChange={(e) =>
                      updateAddedShape(selectedAddedShape.id, {
                        height: Math.max(4, Number(e.target.value) || 4),
                      })
                    }
                  />
                </label>
              </div>
              <button
                type="button"
                className="btn btn-danger-solid btn-sm"
                onClick={() => deleteSelected()}
              >
                刪除圖形
              </button>
            </div>
          )}

          {/* Added Annotation Properties */}
          {selectedAddedAnnotation && (
            <div className="editor-props-form">
              <div className="editor-prop-badge">PDF 註解（非原有正文）</div>
              <label className="editor-field">
                <span>註解類型</span>
                <select
                  value={selectedAddedAnnotation.kind}
                  onChange={(e) =>
                    updateAddedAnnotation(selectedAddedAnnotation.id, {
                      kind: e.target.value as "note" | "highlight" | "freetext",
                      width: e.target.value === "note" ? 24 : 140,
                      height: e.target.value === "note" ? 24 : 28,
                    })
                  }
                >
                  <option value="note">文字附註 (Sticky Note)</option>
                  <option value="highlight">螢光標記 (Highlight)</option>
                  <option value="freetext">自由文字註解 (FreeText)</option>
                </select>
              </label>
              <label className="editor-field">
                <span>註解內容</span>
                <textarea
                  rows={3}
                  value={selectedAddedAnnotation.contents}
                  onChange={(e) =>
                    updateAddedAnnotation(selectedAddedAnnotation.id, { contents: e.target.value })
                  }
                />
              </label>
              <div className="editor-field-row">
                <label className="editor-field">
                  <span>作者</span>
                  <input
                    type="text"
                    value={selectedAddedAnnotation.author}
                    onChange={(e) =>
                      updateAddedAnnotation(selectedAddedAnnotation.id, { author: e.target.value })
                    }
                  />
                </label>
                <label className="editor-field">
                  <span>顏色</span>
                  <input
                    type="color"
                    value={selectedAddedAnnotation.color}
                    onChange={(e) =>
                      updateAddedAnnotation(selectedAddedAnnotation.id, { color: e.target.value })
                    }
                  />
                </label>
              </div>
              <button
                type="button"
                className="btn btn-danger-solid btn-sm"
                onClick={() => deleteSelected()}
              >
                刪除註解
              </button>
            </div>
          )}
        </aside>
      </div>

      {/* Bottom Status Bar */}
      <footer className="editor-statusbar">
        <div className="editor-status-left">
          <button
            type="button"
            className="editor-nav-mini"
            disabled={currentPage <= 1}
            onClick={() => void setCurrentPage(currentPage - 1)}
            aria-label="上一頁"
          >
            <IconChevronLeft size={14} />
          </button>
          <span>
            第 {currentPage} / {docInfo.pageCount} 頁
          </span>
          <button
            type="button"
            className="editor-nav-mini"
            disabled={currentPage >= docInfo.pageCount}
            onClick={() => void setCurrentPage(currentPage + 1)}
            aria-label="下一頁"
          >
            <IconChevronRight size={14} />
          </button>
          <span className="editor-status-sep">|</span>
          <span>縮放 {Math.round(zoom * 100)}%</span>
          {loadingPage && <span>（正在解析頁面物件...）</span>}
        </div>
        <div className="editor-status-right">
          {statusMessage && <span className="editor-status-ok">{statusMessage}</span>}
          {lastSavedPath && (
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => void invoke("reveal_in_explorer", { path: lastSavedPath })}
            >
              開啟輸出資料夾
            </button>
          )}
          <span className={`editor-dirty-pill ${hasUnsavedChanges ? "dirty" : ""}`}>
            {saving ? "儲存中..." : hasUnsavedChanges ? "未儲存變更" : "已同步"}
          </span>
        </div>
      </footer>
    </div>
  );
}
