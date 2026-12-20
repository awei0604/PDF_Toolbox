import React, { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import * as pdfjsLib from "pdfjs-dist";
import type { PDFDocumentProxy } from "pdfjs-dist";
import CustomSelect from "../components/CustomSelect";
import PageThumbnailCard from "../components/PageThumbnailCard";
import ScrubNumberInput from "../components/ScrubNumberInput";
import UploadDropzone from "../components/UploadDropzone";
import { acquirePdfDocument } from "../utils/pdfDocCache";
import {
  EDITOR_SHORTCUTS,
  handleEditorKeyDown,
  isEditableInputTarget,
} from "../utils/editorShortcuts";
import {
  EditorTooltipButton,
  IconAlignCenter,
  IconAlignLeft,
  IconAlignRight,
  IconAnnotation,
  IconChevronLeft,
  IconChevronRight,
  IconCopy,
  IconCrop,
  IconCropReset,
  IconEllipse,
  IconFill,
  IconFolderOpen,
  IconFontImport,
  IconImage,
  IconLine,
  IconPageInsert,
  IconPaste,
  IconRect,
  IconRedo,
  IconSave,
  IconSelect,
  IconText,
  IconTrash,
  IconUndo,
  IconZoomIn,
  IconZoomOut,
} from "../components/EditorIcons";
import {
  getEditorPageCacheKey,
  nativeEditKey,
  useEditorStore,
  type InsertPosition,
} from "../store/useEditorStore";

interface EditorPageProps {
  isDragging: boolean;
}

const MIN_SIDEBAR_WIDTH = 160;
const MAX_SIDEBAR_WIDTH = 420;
const DEFAULT_SIDEBAR_WIDTH = 220;

export default function EditorPage({ isDragging }: EditorPageProps) {
  const {
    docInfo,
    loadedDocs,
    currentPageId,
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
    pendingInsertDoc,
    openingInsertDoc,
    insertRangeSpec,
    insertPosition,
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
    selectPageById,
    setZoom,
    setActiveTool,
    setSelected,
    setError,
    importFontDialog,
    movePage,
    rotatePage,
    duplicatePage,
    deletePage,
    prepareInsertPdfDialog,
    cancelInsertPdf,
    setInsertRangeSpec,
    setInsertPosition,
    confirmInsertPages,
    updateNativeText,
    deleteNativeText,
    deleteNativeImage,
    updateNativeImage,
    addTextBox,
    updateAddedText,
    addImageDialogCentered,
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

  const bodyRef = useRef<HTMLDivElement | null>(null);
  const canvasPaneRef = useRef<HTMLElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const overlayRef = useRef<HTMLDivElement | null>(null);

  const [sidebarWidth, setSidebarWidth] = useState(DEFAULT_SIDEBAR_WIDTH);
  const [splitterDragging, setSplitterDragging] = useState(false);
  const [dragFromPageIdx, setDragFromPageIdx] = useState<number | null>(null);
  const [dragOverPageIdx, setDragOverPageIdx] = useState<number | null>(null);

  const [loadedFontFaces, setLoadedFontFaces] = useState<Record<string, string>>({});
  const fontFaceLoadingRef = useRef<Set<string>>(new Set());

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
  const [pdfjsItems, setPdfjsItems] = useState<
    Array<{ x: number; y: number; width: number; height: number }>
  >([]);
  const cleanPagePdfCacheRef = useRef<Map<string, Uint8Array>>(new Map());
  const [drawShapeState, setDrawShapeState] = useState<{
    kind: "rect" | "line" | "ellipse";
    startX: number;
    startY: number;
    curX: number;
    curY: number;
  } | null>(null);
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

  const currentPageEntry =
    edits.pages.find((p) => p.id === currentPageId) ?? edits.pages[currentPage - 1] ?? null;
  const currentPageObj = currentPageEntry
    ? pageObjects[getEditorPageCacheKey(currentPageEntry.docId, currentPageEntry.sourcePage)]
    : undefined;
  const activePageId = currentPageEntry?.id ?? "";
  // Collect all omitted content-stream op indices on the active page so the underlying
  // PDF.js canvas physically excludes original text/images that have been edited or deleted.
  const omittedOpIndices = useMemo(() => {
    if (!activePageId) return [] as number[];
    const set = new Set<number>();
    for (const te of Object.values(edits.textEdits)) {
      if (te.pageId === activePageId) {
        if (te.opIndices && te.opIndices.length > 0) {
          for (const idx of te.opIndices) set.add(idx);
        } else {
          set.add(te.opIndex);
        }
      }
    }
    for (const ie of Object.values(edits.imageEdits)) {
      if (ie.pageId === activePageId && ie.deleted) {
        set.add(ie.opIndex);
      }
    }
    return Array.from(set).sort((a, b) => a - b);
  }, [activePageId, edits.textEdits, edits.imageEdits]);
  const omittedOpIndicesKey = omittedOpIndices.join(",");
  const effectiveRotation = currentPageEntry
    ? ((currentPageObj?.rotation ?? 0) + currentPageEntry.rotationDelta) % 360
    : 0;
  const rawPdfWidth = currentPageObj?.width ?? 595.28;
  const rawPdfHeight = currentPageObj?.height ?? 841.89;
  const pdfWidth =
    effectiveRotation === 90 || effectiveRotation === 270 ? rawPdfHeight : rawPdfWidth;
  const pdfHeight =
    effectiveRotation === 90 || effectiveRotation === 270 ? rawPdfWidth : rawPdfHeight;
  const scaleX = canvasSize.width / pdfWidth;
  const scaleY = canvasSize.height / pdfHeight;

  // Ensure imported fonts (and any explicitly selected font) are loaded via FontFace API for accurate canvas preview
  function ensureFontFaceLoaded(fontPath: string | null | undefined) {
    if (!fontPath) return;
    if (loadedFontFaces[fontPath] || fontFaceLoadingRef.current.has(fontPath)) return;
    const found = fonts.find((f) => f.path === fontPath);
    if (!found) return;
    // Load user-imported fonts or any font whose CSS name might not match Windows system font naming.
    fontFaceLoadingRef.current.add(fontPath);
    void (async () => {
      try {
        const b64 = await invoke<string>("editor_read_font_data", { path: fontPath });
        const bin = atob(b64);
        const buf = new Uint8Array(bin.length);
        for (let i = 0; i < bin.length; i += 1) {
          buf[i] = bin.charCodeAt(i);
        }
        const safeName = `pdftb-font-${found.id.replace(/[^a-zA-Z0-9_-]/g, "_")}`;
        const face = new FontFace(safeName, buf.buffer);
        await face.load();
        document.fonts.add(face);
        setLoadedFontFaces((prev) => ({ ...prev, [fontPath]: safeName }));
      } catch {
        // Silently fall back to CSS font-family stack if FontFace fails to parse.
      }
    })();
  }

  function resolveCssFontFamily(fontPath: string | null | undefined): string | undefined {
    if (!fontPath) return undefined;
    const found = fonts.find((f) => f.path === fontPath);
    if (!found) return undefined;
    const loadedName = loadedFontFaces[fontPath];
    const parts: string[] = [];
    if (loadedName) parts.push(`"${loadedName}"`);
    if (found.family) parts.push(`"${found.family}"`);
    if (found.familyEn && found.familyEn !== found.family) parts.push(`"${found.familyEn}"`);
    if (found.postscriptName) parts.push(`"${found.postscriptName}"`);
    parts.push("sans-serif");
    return parts.join(", ");
  }

  // Trigger FontFace loading for fonts used on current page
  useEffect(() => {
    const usedPaths = new Set<string>();
    for (const tb of edits.addedTexts) {
      if (tb.pageId === activePageId && tb.fontPath) usedPaths.add(tb.fontPath);
    }
    for (const te of Object.values(edits.textEdits)) {
      if (te.pageId === activePageId && te.fontPath) usedPaths.add(te.fontPath);
    }
    for (const fp of usedPaths) {
      const f = fonts.find((item) => item.path === fp);
      if (f && f.source === "imported") {
        ensureFontFaceLoaded(fp);
      }
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activePageId, edits.addedTexts, edits.textEdits, fonts]);

  // Memoized font options for CustomSelect dropdowns in the top context toolbar
  const embeddableFontOptions = useMemo(
    () =>
      fonts
        .filter((f) => f.embeddingAllowed)
        .map((f) => ({
          value: f.path,
          label: `${f.family}${f.source === "imported" ? " [匯入]" : ""}${
            f.supportsCjk ? " (中日文)" : ""
          }`,
        })),
    [fonts],
  );

  // Draggable splitter between left page thumbnails and center canvas
  useEffect(() => {
    if (!splitterDragging) return;

    function onPointerMove(e: PointerEvent) {
      const containerRect = bodyRef.current?.getBoundingClientRect();
      if (!containerRect) return;
      const maxAllowed = Math.min(
        MAX_SIDEBAR_WIDTH,
        Math.max(MIN_SIDEBAR_WIDTH, containerRect.width - 340),
      );
      const next = Math.max(
        MIN_SIDEBAR_WIDTH,
        Math.min(maxAllowed, Math.round(e.clientX - containerRect.left)),
      );
      setSidebarWidth(next);
    }

    function onPointerUp() {
      setSplitterDragging(false);
    }

    window.addEventListener("pointermove", onPointerMove);
    window.addEventListener("pointerup", onPointerUp);
    return () => {
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
    };
  }, [splitterDragging]);

  // Ctrl + Mouse Wheel zoom strictly on the PDF preview canvas pane (does not affect document contents)
  useEffect(() => {
    const pane = canvasPaneRef.current;
    if (!pane || !docInfo) return;

    function onWheel(e: WheelEvent) {
      if (!(e.ctrlKey || e.metaKey)) return;
      if (isEditableInputTarget(e.target)) return;
      e.preventDefault();
      const delta = e.deltaY < 0 ? 0.1 : -0.1;
      const current = useEditorStore.getState().zoom;
      useEditorStore.getState().setZoom(current + delta);
    }

    pane.addEventListener("wheel", onWheel, { passive: false });
    return () => pane.removeEventListener("wheel", onWheel);
  }, [docInfo]);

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

  // Handle interactive corner resize, line endpoint drag, and center-fixed rotation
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

        const rad = (prev.origRot * Math.PI) / 180;
        const cos = Math.cos(rad);
        const sin = Math.sin(rad);
        const localDx = dxPdf * cos + -dyPdf * sin;
        const localDy = -dxPdf * sin + -dyPdf * cos;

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

  // Handle rubber-band drawing of shapes & lines
  useEffect(() => {
    if (!drawShapeState || !activePageId) return;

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
          addShape(activePageId, "line", startX, startY, 100, 0);
        } else {
          addShape(
            activePageId,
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
          addShape(activePageId, kind, Math.max(0, startX), Math.max(0, startY - 60), 120, 60);
        } else {
          addShape(
            activePageId,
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
  }, [drawShapeState, activePageId, pdfWidth, pdfHeight, scaleX, scaleY, addShape]);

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
        onSelectTool: (tool) => {
          if (tool === "image") {
            void addImageDialogCentered();
            return;
          }
          setActiveTool(tool);
        },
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
          setCroppingImageId(null);
          setActiveTool("select");
        },
      });
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    addImageDialogCentered,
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

  // Render active PDF page via PDF.js.
  // When any native text/image on this page is edited or deleted, fetch a clean single-page PDF
  // with those operators physically removed so original text never ghosts beneath the new preview.
  useEffect(() => {
    if (!currentPageEntry || !canvasRef.current) return;
    const docMeta = loadedDocs[currentPageEntry.docId];
    if (!docMeta) return;

    let cancelled = false;
    let renderTask: { cancel: () => void; promise: Promise<void> } | null = null;
    let ownedCleanDoc: PDFDocumentProxy | null = null;

    async function render() {
      try {
        setRenderError(null);
        let pdfDoc: PDFDocumentProxy;
        let renderPageNum = currentPageEntry!.sourcePage;

        if (omittedOpIndices.length > 0) {
          const cacheKey = `${currentPageEntry!.sourcePath}::${currentPageEntry!.sourcePage}::${omittedOpIndicesKey}`;
          let cleanBytes = cleanPagePdfCacheRef.current.get(cacheKey);
          if (!cleanBytes) {
            const raw = await invoke<number[]>("editor_build_clean_page_pdf", {
              path: currentPageEntry!.sourcePath,
              pageNumber: currentPageEntry!.sourcePage,
              omitOpIndices: omittedOpIndices,
            });
            cleanBytes = new Uint8Array(raw);
            // Bounded LRU cache (max 20 entries)
            if (cleanPagePdfCacheRef.current.size >= 20) {
              const oldestKey = cleanPagePdfCacheRef.current.keys().next().value;
              if (oldestKey) cleanPagePdfCacheRef.current.delete(oldestKey);
            }
            cleanPagePdfCacheRef.current.set(cacheKey, cleanBytes);
          } else {
            // Refresh LRU recency
            cleanPagePdfCacheRef.current.delete(cacheKey);
            cleanPagePdfCacheRef.current.set(cacheKey, cleanBytes);
          }
          if (cancelled) return;
          const loadingTask = pdfjsLib.getDocument({ data: cleanBytes.slice() });
          ownedCleanDoc = await loadingTask.promise;
          if (cancelled) {
            await ownedCleanDoc.destroy();
            ownedCleanDoc = null;
            return;
          }
          pdfDoc = ownedCleanDoc;
          renderPageNum = 1;
        } else {
          pdfDoc = await acquirePdfDocument(currentPageEntry!.docId, docMeta.sizeBytes);
        }

        if (cancelled) return;
        const page = await pdfDoc.getPage(renderPageNum);
        if (cancelled) return;

        const effRot = (page.rotate + currentPageEntry!.rotationDelta) % 360;
        const dpr = window.devicePixelRatio || 1;
        const cssViewport = page.getViewport({ scale: zoom, rotation: effRot });
        const hiDpiViewport = page.getViewport({ scale: zoom * dpr, rotation: effRot });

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

        // Capture individual PDF.js glyph spans ONLY from the unmodified page so hit-boxes
        // stay anchored strictly to each independent block and never bleed across columns.
        if (omittedOpIndices.length === 0) {
          try {
            if (effRot === 0) {
              const tc = await page.getTextContent();
              if (!cancelled) {
                const items: Array<{ x: number; y: number; width: number; height: number }> = [];
                for (const rawItem of tc.items) {
                  if (!("str" in rawItem) || !rawItem.str.trim()) continue;
                  const tr = rawItem.transform;
                  const ix = tr[4];
                  const iy = tr[5];
                  const ih = Math.max(Math.hypot(tr[2], tr[3]), Math.abs(rawItem.height || 0), 4);
                  const iw = Math.max(rawItem.width || 0, 1);
                  items.push({ x: ix, y: iy, width: iw, height: ih });
                }
                setPdfjsItems(items);
              }
            } else {
              setPdfjsItems([]);
            }
          } catch {
            // ignore text content extraction errors
          }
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
      if (ownedCleanDoc) {
        void ownedCleanDoc.destroy().catch(() => {});
      }
    };
  }, [currentPageEntry, loadedDocs, zoom, omittedOpIndices, omittedOpIndicesKey]);

  function pdfToCssRect(x: number, y: number, w: number, h: number) {
    return {
      left: x * scaleX,
      top: (pdfHeight - y - h) * scaleY,
      width: Math.max(8, w * scaleX),
      height: Math.max(8, h * scaleY),
    };
  }

  function handleOverlayPointerDown(e: React.PointerEvent<HTMLDivElement>) {
    if (!docInfo || !activePageId) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const clickX = Math.max(0, Math.min(pdfWidth, (e.clientX - rect.left) / scaleX));
    const clickY = Math.max(0, Math.min(pdfHeight, pdfHeight - (e.clientY - rect.top) / scaleY));

    if (activeTool === "select") {
      if (e.target === e.currentTarget) {
        setSelected(null);
        setEditingTextId(null);
        setEditingAnnotId(null);
        setEditingNativeTextId(null);
        setCroppingImageId(null);
      }
      return;
    }

    e.preventDefault();
    setEditingTextId(null);
    setEditingAnnotId(null);
    setEditingNativeTextId(null);
    setCroppingImageId(null);

    if (activeTool === "text") {
      addTextBox(
        activePageId,
        Math.round(clickX * 10) / 10,
        Math.max(0, Math.round((clickY - 36) * 10) / 10),
      );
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
      addAnnotation(activePageId, Math.round(clickX * 10) / 10, Math.round(clickY * 10) / 10);
    }
  }

  // Filter added objects for current page entry
  const pageAddedTexts = edits.addedTexts.filter((t) => t.pageId === activePageId);
  const pageAddedImages = edits.addedImages.filter((i) => i.pageId === activePageId);
  const pageAddedShapes = edits.addedShapes.filter((s) => s.pageId === activePageId);
  const pageAddedAnnotations = edits.addedAnnotations.filter((a) => a.pageId === activePageId);

  // Empty state (no PDF opened)
  if (!docInfo) {
    return (
      <>
        <header className="page-header">
          <div>
            <h1 className="page-title">PDF 編輯器</h1>
            <p className="page-desc">
              整合頁面縮圖管理（排序、旋轉、複製、刪除、插入）與文字、圖片、圖形、註解編輯。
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
              hint="開啟後可同時管理頁面縮圖並編輯文字、透明圖片、圖形與註解"
              isDragging={isDragging}
              loading={loadingDoc}
              onSelect={() => void openPdfDialog()}
            />
          </section>
        </div>
      </>
    );
  }

  // Selected object lookup (for top context toolbar & bottom numeric metrics bar)
  const selectedNativeText =
    selected?.kind === "nativeText" && selected.pageId === activePageId
      ? currentPageObj?.textRuns.find((r) => r.id === selected.id) ?? null
      : null;
  const selectedNativeTextEdit = selectedNativeText
    ? edits.textEdits[nativeEditKey(activePageId, selectedNativeText.id)] ?? null
    : null;

  const selectedNativeImage =
    selected?.kind === "nativeImage" && selected.pageId === activePageId
      ? currentPageObj?.images.find((i) => i.id === selected.id) ?? null
      : null;
  const selectedNativeImageEdit = selectedNativeImage
    ? edits.imageEdits[nativeEditKey(activePageId, selectedNativeImage.id)] ?? null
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
      {/* Top Primary Toolbar */}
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
            label="新增圖片"
            shortcut={EDITOR_SHORTCUTS.image.shortcut}
            onClick={() => void addImageDialogCentered()}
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
            disabled={
              !selected || selected.kind === "nativeText" || selected.kind === "nativeImage"
            }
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
            disabled={zoom <= 0.35}
            onClick={() => setZoom(zoom - 0.15)}
          >
            <IconZoomOut />
          </EditorTooltipButton>
          <span className="editor-zoom-label" title="可按住 Ctrl 並滾動滑鼠滾輪縮放">
            {Math.round(zoom * 100)}%
          </span>
          <EditorTooltipButton
            label={EDITOR_SHORTCUTS.zoomIn.label}
            shortcut={EDITOR_SHORTCUTS.zoomIn.shortcut}
            disabled={zoom >= 3.0}
            onClick={() => setZoom(zoom + 0.15)}
          >
            <IconZoomIn />
          </EditorTooltipButton>
        </div>

        <div className="editor-toolbar-sep" />

        <div className="editor-toolbar-group">
          <EditorTooltipButton label="匯入字型 (.ttf / .otf)" onClick={() => void importFontDialog()}>
            <IconFontImport />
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

      {/* Contextual Object Toolbar (replaces the removed right properties panel) */}
      {selected && (
        <div className="editor-context-bar" role="toolbar" aria-label="選取物件操作列">
          {/* Native Text */}
          {selectedNativeText && (
            <>
              <span className="editor-context-badge">既有文字</span>
              <div className="editor-context-select">
                <CustomSelect
                  ariaLabel="字型"
                  value={selectedNativeTextEdit?.fontPath ?? ""}
                  options={[
                    { value: "", label: "保留原字型（純英數）" },
                    ...embeddableFontOptions,
                  ]}
                  onChange={(val) => {
                    if (val) ensureFontFaceLoaded(val);
                    updateNativeText(activePageId, selectedNativeText, { fontPath: val || null });
                  }}
                />
              </div>
              <ScrubNumberInput
                label="字級"
                value={
                  selectedNativeTextEdit ? selectedNativeTextEdit.fontSize : selectedNativeText.fontSize
                }
                min={4}
                max={144}
                step={0.5}
                unit="pt"
                onChange={(val) =>
                  updateNativeText(activePageId, selectedNativeText, { fontSize: val })
                }
              />
              <input
                type="color"
                className="editor-context-color"
                title="文字顏色"
                value={selectedNativeTextEdit ? selectedNativeTextEdit.color : selectedNativeText.color}
                onChange={(e) =>
                  updateNativeText(activePageId, selectedNativeText, { color: e.target.value })
                }
              />
              <EditorTooltipButton
                label="編輯文字內容"
                onClick={() => setEditingNativeTextId(selectedNativeText.id)}
              >
                <IconText />
              </EditorTooltipButton>
              {selectedNativeText.isSubsetFont && (
                <span className="editor-context-warn" title={selectedNativeText.editabilityNote ?? ""}>
                  子集字型：{selectedNativeText.fontName}
                </span>
              )}
              <EditorTooltipButton
                label="刪除既有文字"
                shortcut="Delete"
                onClick={() => deleteNativeText(activePageId, selectedNativeText)}
              >
                <IconTrash />
              </EditorTooltipButton>
            </>
          )}

          {/* Native Image */}
          {selectedNativeImage && (
            <>
              <span className="editor-context-badge">既有圖片</span>
              <span className="editor-context-meta">
                {selectedNativeImage.xobjectName} ({selectedNativeImage.pixelWidth} ×{" "}
                {selectedNativeImage.pixelHeight} px)
              </span>
              <EditorTooltipButton
                label="刪除圖片"
                shortcut="Delete"
                onClick={() => deleteNativeImage(activePageId, selectedNativeImage)}
              >
                <IconTrash />
              </EditorTooltipButton>
            </>
          )}

          {/* Added Text Box */}
          {selectedAddedText && (
            <>
              <span className="editor-context-badge">文字方塊</span>
              <div className="editor-context-select">
                <CustomSelect
                  ariaLabel="字型"
                  value={selectedAddedText.fontPath ?? ""}
                  options={[
                    { value: "", label: "標準 Helvetica（純英數）" },
                    ...embeddableFontOptions,
                  ]}
                  onChange={(val) => {
                    if (val) ensureFontFaceLoaded(val);
                    updateAddedText(selectedAddedText.id, { fontPath: val || null });
                  }}
                />
              </div>
              <ScrubNumberInput
                label="字級"
                value={selectedAddedText.fontSize}
                min={6}
                max={144}
                step={0.5}
                unit="pt"
                onChange={(val) => updateAddedText(selectedAddedText.id, { fontSize: val })}
              />
              <input
                type="color"
                className="editor-context-color"
                title="文字顏色"
                value={selectedAddedText.color}
                onChange={(e) => updateAddedText(selectedAddedText.id, { color: e.target.value })}
              />
              <EditorTooltipButton
                label="靠左對齊"
                active={selectedAddedText.align === "left"}
                onClick={() => updateAddedText(selectedAddedText.id, { align: "left" })}
              >
                <IconAlignLeft />
              </EditorTooltipButton>
              <EditorTooltipButton
                label="置中對齊"
                active={selectedAddedText.align === "center"}
                onClick={() => updateAddedText(selectedAddedText.id, { align: "center" })}
              >
                <IconAlignCenter />
              </EditorTooltipButton>
              <EditorTooltipButton
                label="靠右對齊"
                active={selectedAddedText.align === "right"}
                onClick={() => updateAddedText(selectedAddedText.id, { align: "right" })}
              >
                <IconAlignRight />
              </EditorTooltipButton>
              <EditorTooltipButton
                label="刪除文字方塊"
                shortcut="Delete"
                onClick={() => deleteSelected()}
              >
                <IconTrash />
              </EditorTooltipButton>
            </>
          )}

          {/* Added Image */}
          {selectedAddedImage && (
            <>
              <span className="editor-context-badge">圖片</span>
              <span className="editor-context-meta" title={selectedAddedImage.previewName}>
                {selectedAddedImage.previewName}
              </span>
              <EditorTooltipButton
                label={croppingImageId === selectedAddedImage.id ? "完成裁剪" : "裁剪圖片"}
                active={croppingImageId === selectedAddedImage.id}
                onClick={() =>
                  setCroppingImageId((prev) =>
                    prev === selectedAddedImage.id ? null : selectedAddedImage.id,
                  )
                }
              >
                <IconCrop />
              </EditorTooltipButton>
              <EditorTooltipButton
                label="重設裁剪"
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
                <IconCropReset />
              </EditorTooltipButton>
              <EditorTooltipButton
                label="刪除圖片"
                shortcut="Delete"
                onClick={() => deleteSelected()}
              >
                <IconTrash />
              </EditorTooltipButton>
            </>
          )}

          {/* Added Shape */}
          {selectedAddedShape && (
            <>
              <span className="editor-context-badge">
                {selectedAddedShape.kind === "rect"
                  ? "矩形"
                  : selectedAddedShape.kind === "line"
                    ? "直線"
                    : "橢圓"}
              </span>
              <input
                type="color"
                className="editor-context-color"
                title="線條顏色"
                value={selectedAddedShape.strokeColor}
                onChange={(e) =>
                  updateAddedShape(selectedAddedShape.id, { strokeColor: e.target.value })
                }
              />
              <ScrubNumberInput
                label="線寬"
                value={selectedAddedShape.strokeWidth}
                min={0.5}
                max={20}
                step={0.5}
                unit="pt"
                onChange={(val) => updateAddedShape(selectedAddedShape.id, { strokeWidth: val })}
              />
              {selectedAddedShape.kind !== "line" && (
                <>
                  <EditorTooltipButton
                    label={selectedAddedShape.fillColor ? "取消填滿" : "啟用填滿"}
                    active={selectedAddedShape.fillColor !== null}
                    onClick={() =>
                      updateAddedShape(selectedAddedShape.id, {
                        fillColor: selectedAddedShape.fillColor ? null : "#DBEAFE",
                      })
                    }
                  >
                    <IconFill />
                  </EditorTooltipButton>
                  {selectedAddedShape.fillColor && (
                    <input
                      type="color"
                      className="editor-context-color"
                      title="填滿顏色"
                      value={selectedAddedShape.fillColor}
                      onChange={(e) =>
                        updateAddedShape(selectedAddedShape.id, { fillColor: e.target.value })
                      }
                    />
                  )}
                </>
              )}
              <EditorTooltipButton
                label="刪除圖形"
                shortcut="Delete"
                onClick={() => deleteSelected()}
              >
                <IconTrash />
              </EditorTooltipButton>
            </>
          )}

          {/* Added Annotation */}
          {selectedAddedAnnotation && (
            <>
              <span className="editor-context-badge">PDF 註解</span>
              <div className="editor-context-select">
                <CustomSelect
                  ariaLabel="註解類型"
                  value={selectedAddedAnnotation.kind}
                  options={[
                    { value: "note", label: "文字附註 (Sticky Note)" },
                    { value: "highlight", label: "螢光標記 (Highlight)" },
                    { value: "freetext", label: "自由文字 (FreeText)" },
                  ]}
                  onChange={(val) =>
                    updateAddedAnnotation(selectedAddedAnnotation.id, {
                      kind: val as "note" | "highlight" | "freetext",
                      width: val === "note" ? 24 : 140,
                      height: val === "note" ? 24 : 28,
                    })
                  }
                />
              </div>
              <input
                type="text"
                className="editor-context-text-input"
                title="作者"
                placeholder="作者"
                value={selectedAddedAnnotation.author}
                onChange={(e) =>
                  updateAddedAnnotation(selectedAddedAnnotation.id, { author: e.target.value })
                }
              />
              <input
                type="color"
                className="editor-context-color"
                title="註解顏色"
                value={selectedAddedAnnotation.color}
                onChange={(e) =>
                  updateAddedAnnotation(selectedAddedAnnotation.id, { color: e.target.value })
                }
              />
              <EditorTooltipButton
                label="刪除註解"
                shortcut="Delete"
                onClick={() => deleteSelected()}
              >
                <IconTrash />
              </EditorTooltipButton>
            </>
          )}
        </div>
      )}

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

      {/* Main 2-Column Workspace with Draggable Splitter */}
      <div ref={bodyRef} className="editor-body">
        {/* Left Integrated Page Management Thumbnails */}
        <aside
          className="editor-pages-pane"
          style={{ width: sidebarWidth }}
          aria-label="頁面管理與縮圖"
        >
          <div className="editor-pages-header">
            <span className="editor-pane-title">頁面 ({edits.pages.length})</span>
            <EditorTooltipButton
              label="從其他 PDF 插入頁面"
              disabled={saving || openingInsertDoc}
              onClick={() => void prepareInsertPdfDialog()}
            >
              <IconPageInsert size={15} />
            </EditorTooltipButton>
          </div>

          {pendingInsertDoc && (
            <div className="editor-insert-panel">
              <div className="editor-insert-title" title={pendingInsertDoc.name}>
                插入：{pendingInsertDoc.name} ({pendingInsertDoc.pageCount} 頁)
              </div>
              <label className="editor-insert-row">
                <span>頁碼範圍</span>
                <input
                  type="text"
                  className="input-text"
                  value={insertRangeSpec}
                  placeholder={`1-${pendingInsertDoc.pageCount}`}
                  onChange={(e) => setInsertRangeSpec(e.target.value)}
                />
              </label>
              <div className="editor-insert-row">
                <span>插入位置</span>
                <CustomSelect
                  ariaLabel="插入位置"
                  value={insertPosition}
                  options={[
                    { value: "afterSelected", label: `第 ${currentPage} 頁後` },
                    { value: "start", label: "文件開頭" },
                    { value: "end", label: "文件結尾" },
                  ]}
                  onChange={(val) => setInsertPosition(val as InsertPosition)}
                />
              </div>
              <div className="editor-insert-actions">
                <button
                  type="button"
                  className="btn btn-primary btn-sm"
                  onClick={() => void confirmInsertPages()}
                >
                  確認插入
                </button>
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() => void cancelInsertPdf()}
                >
                  取消
                </button>
              </div>
            </div>
          )}

          <div className="editor-thumb-list">
            {edits.pages.map((item, idx) => {
              const meta = loadedDocs[item.docId];
              return (
                <PageThumbnailCard
                  key={item.id}
                  item={item}
                  index={idx}
                  totalCount={edits.pages.length}
                  docSizeBytes={meta?.sizeBytes ?? 0}
                  selected={item.id === activePageId}
                  disabled={saving}
                  isDragTarget={
                    dragFromPageIdx !== null &&
                    dragOverPageIdx === idx &&
                    dragFromPageIdx !== idx
                  }
                  onSelect={() => void selectPageById(item.id)}
                  onMoveLeft={() => movePage(idx, idx - 1)}
                  onMoveRight={() => movePage(idx, idx + 1)}
                  onRotateRight={() => rotatePage(idx, 90)}
                  onDuplicate={() => duplicatePage(idx)}
                  onDelete={() => deletePage(idx)}
                  onDragStart={() => setDragFromPageIdx(idx)}
                  onDragEnter={() => setDragOverPageIdx(idx)}
                  onDragEnd={() => {
                    setDragFromPageIdx(null);
                    setDragOverPageIdx(null);
                  }}
                  onDrop={() => {
                    if (dragFromPageIdx !== null && dragFromPageIdx !== idx) {
                      movePage(dragFromPageIdx, idx);
                    }
                    setDragFromPageIdx(null);
                    setDragOverPageIdx(null);
                  }}
                />
              );
            })}
          </div>
        </aside>

        {/* Draggable Horizontal Splitter */}
        <div
          role="separator"
          aria-orientation="vertical"
          aria-label="調整左側縮圖區寬度"
          title="左右拖曳調整頁面縮圖區寬度"
          className={`editor-splitter ${splitterDragging ? "is-dragging" : ""}`}
          onPointerDown={(e) => {
            e.preventDefault();
            setSplitterDragging(true);
          }}
        />

        {/* Center Canvas Area */}
        <section ref={canvasPaneRef} className="editor-canvas-pane" aria-label="PDF 編輯畫布">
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
              {/* 1. Native Text Runs (shown directly on unrotated pages) */}
              {effectiveRotation === 0 &&
                currentPageObj?.textRuns.map((run) => {
                  const edit = edits.textEdits[nativeEditKey(activePageId, run.id)];
                  const isDeleted = edit?.deleted ?? false;
                  const isSelected =
                    selected?.kind === "nativeText" &&
                    selected.pageId === activePageId &&
                    selected.id === run.id;
                  const isEditingInline = editingNativeTextId === run.id && !isDeleted;
                  // Tightly refine block bounding box using ONLY individual PDF.js text items
                  // that fall strictly inside this block's bounds (never bleeding into neighboring columns).
                  let boxX = run.x;
                  let boxY = run.y;
                  let boxRight = run.x + run.width;
                  let boxTop = run.y + run.height;
                  const tolX = 4;
                  const tolY = Math.max(3, run.fontSize * 0.35);
                  const matched = pdfjsItems.filter((it) => {
                    const itCx = it.x + it.width / 2;
                    const itBaseline = it.y;
                    const inX = it.x >= run.x - tolX && itCx <= run.x + run.width + tolX;
                    const inY =
                      itBaseline >= run.y - tolY && itBaseline <= run.y + run.height + tolY;
                    return inX && inY;
                  });
                  if (matched.length > 0 && !edit) {
                    boxX = Math.min(...matched.map((m) => m.x));
                    boxRight = Math.max(...matched.map((m) => m.x + m.width));
                    const minBase = Math.min(...matched.map((m) => m.y));
                    const maxTop = Math.max(...matched.map((m) => m.y + m.height * 0.92));
                    boxY = minBase - run.fontSize * 0.22;
                    boxTop = maxTop;
                  }
                  const displayText = edit ? edit.newText : run.text;
                  const isMultiLineBlock =
                    displayText.includes("\n") || run.height > run.fontSize * 1.7;
                  const effectiveLineH = run.lineHeight && run.lineHeight > run.fontSize * 0.8
                    ? run.lineHeight
                    : run.fontSize * 1.25;
                  const pos = pdfToCssRect(
                    boxX,
                    boxY,
                    Math.max(8, boxRight - boxX),
                    Math.max(run.fontSize * 1.15, boxTop - boxY),
                  );

                  return (
                    <div
                      key={run.id}
                      className={`editor-hit-text ${isSelected ? "selected" : ""} ${
                        isEditingInline ? "editing" : ""
                      } ${edit && !isDeleted ? "modified" : ""} ${isDeleted ? "deleted" : ""}`}
                      style={{
                        ...pos,
                        pointerEvents: activeTool === "select" ? "auto" : "none",
                      }}
                      title={
                        isDeleted
                          ? "已標記刪除（儲存時將從 PDF 內容移除）"
                          : isMultiLineBlock
                            ? "雙擊編輯多行文字區塊"
                            : "雙擊編輯文字"
                      }
                      onClick={(e) => {
                        e.stopPropagation();
                        setSelected({
                          kind: "nativeText",
                          id: run.id,
                          pageId: activePageId,
                          opIndex: run.opIndex,
                        });
                      }}
                      onDoubleClick={(e) => {
                        if (isDeleted || activeTool !== "select") return;
                        e.stopPropagation();
                        setSelected({
                          kind: "nativeText",
                          id: run.id,
                          pageId: activePageId,
                          opIndex: run.opIndex,
                        });
                        setEditingNativeTextId(run.id);
                      }}
                    >
                      {isEditingInline ? (
                        isMultiLineBlock ? (
                          <textarea
                            className="editor-native-inline-textarea"
                            autoFocus
                            value={displayText}
                            style={{
                              color: edit ? edit.color : run.color,
                              fontSize: `${Math.max(8, (edit ? edit.fontSize : run.fontSize) * scaleY)}px`,
                              lineHeight: `${Math.max(10, effectiveLineH * scaleY)}px`,
                              fontFamily: resolveCssFontFamily(edit?.fontPath),
                            }}
                            onClick={(e) => e.stopPropagation()}
                            onPointerDown={(e) => e.stopPropagation()}
                            onChange={(e) =>
                              updateNativeText(activePageId, run, { newText: e.target.value })
                            }
                            onBlur={() => setEditingNativeTextId(null)}
                            onKeyDown={(e) => {
                              e.stopPropagation();
                              if (e.key === "Escape" || (e.key === "Enter" && (e.ctrlKey || e.metaKey))) {
                                setEditingNativeTextId(null);
                              }
                            }}
                          />
                        ) : (
                          <input
                            type="text"
                            className="editor-native-inline-input"
                            autoFocus
                            value={displayText}
                            style={{
                              color: edit ? edit.color : run.color,
                              fontSize: `${Math.max(8, (edit ? edit.fontSize : run.fontSize) * scaleY)}px`,
                              fontFamily: resolveCssFontFamily(edit?.fontPath),
                            }}
                            onClick={(e) => e.stopPropagation()}
                            onPointerDown={(e) => e.stopPropagation()}
                            onChange={(e) =>
                              updateNativeText(activePageId, run, { newText: e.target.value })
                            }
                            onBlur={() => setEditingNativeTextId(null)}
                            onKeyDown={(e) => {
                              if (e.key === "Escape" || e.key === "Enter") {
                                e.stopPropagation();
                                setEditingNativeTextId(null);
                              }
                            }}
                          />
                        )
                      ) : (
                        edit &&
                        !isDeleted && (
                          <span
                            className="editor-modified-preview"
                            style={{
                              color: edit.color,
                              fontSize: `${Math.max(8, edit.fontSize * scaleY)}px`,
                              lineHeight: `${Math.max(10, effectiveLineH * scaleY)}px`,
                              whiteSpace: "pre-wrap",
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
              {effectiveRotation === 0 &&
                currentPageObj?.images.map((img) => {
                  const edit = edits.imageEdits[nativeEditKey(activePageId, img.id)];
                  const isDeleted = edit?.deleted ?? false;
                  const isSelected =
                    selected?.kind === "nativeImage" &&
                    selected.pageId === activePageId &&
                    selected.id === img.id;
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
                          pageId: activePageId,
                          opIndex: img.opIndex,
                        });
                      }}
                    />
                  );
                })}

              {/* 3. Added Shapes */}
              <svg
                className="editor-shapes-svg"
                width={canvasSize.width}
                height={canvasSize.height}
              >
                {pageAddedShapes.map((sh) => {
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
                      pointerEvents: (activeTool === "select"
                        ? "all"
                        : "none") as React.CSSProperties["pointerEvents"],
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

                {drawShapeState &&
                  (() => {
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

              {/* 4. Added Images (transparent PNG supported + crop bars) */}
              {pageAddedImages.map((img) => {
                const isDraggingThis =
                  dragState?.kind === "addedImage" && dragState.id === img.id;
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
                      background: "transparent",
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
                        background: "transparent",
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

              {/* 5. Added Text Boxes */}
              {pageAddedTexts.map((tb) => {
                const isDraggingThis =
                  dragState?.kind === "addedText" && dragState.id === tb.id;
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
                      renderTransformHandles(
                        "addedText",
                        tb.id,
                        drawX,
                        drawY,
                        drawW,
                        drawH,
                        drawRot,
                      )}
                  </div>
                );
              })}

              {/* 6. Added Annotations */}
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

              {/* 7. Selected Shape Transform Box */}
              {selectedAddedShape &&
                selectedAddedShape.pageId === activePageId &&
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
                            startTransform(
                              e,
                              "line-start",
                              "addedShape",
                              sh.id,
                              drawX,
                              drawY,
                              drawW,
                              drawH,
                              drawRot,
                              { cx, cy },
                            )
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
                            startTransform(
                              e,
                              "line-end",
                              "addedShape",
                              sh.id,
                              drawX,
                              drawY,
                              drawW,
                              drawH,
                              drawRot,
                              { cx, cy },
                            )
                          }
                        />
                        <div
                          className="editor-handle editor-handle-rotate"
                          style={{ left: rotHandle.x, top: rotHandle.y - 5 }}
                          title="以直線中心旋轉"
                          onPointerDown={(e) =>
                            startTransform(
                              e,
                              "rotate",
                              "addedShape",
                              sh.id,
                              drawX,
                              drawY,
                              drawW,
                              drawH,
                              drawRot,
                              { cx, cy },
                            )
                          }
                        />
                      </>
                    );
                  }

                  const bx = drawW >= 0 ? drawX : drawX + drawW;
                  const by = drawH >= 0 ? drawY : drawY + drawH;
                  const pos = pdfToCssRect(
                    bx,
                    by,
                    Math.max(12, Math.abs(drawW)),
                    Math.max(12, Math.abs(drawH)),
                  );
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
      </div>

      {/* Bottom Status Bar with Compact Design-Tool Scrub Numeric Controls */}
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
            第 {currentPage} / {edits.pages.length} 頁
          </span>
          <button
            type="button"
            className="editor-nav-mini"
            disabled={currentPage >= edits.pages.length}
            onClick={() => void setCurrentPage(currentPage + 1)}
            aria-label="下一頁"
          >
            <IconChevronRight size={14} />
          </button>
          <span className="editor-status-sep">|</span>
          <span>縮放 {Math.round(zoom * 100)}%</span>
          {loadingPage && <span>（正在解析頁面物件...）</span>}

          {/* Selected object X / Y / Width / Height / Rotation */}
          {selectedNativeImage && (
            <div className="editor-status-metrics">
              <span className="editor-status-sep">|</span>
              <ScrubNumberInput
                label="X"
                value={selectedNativeImageEdit ? selectedNativeImageEdit.x : selectedNativeImage.x}
                onChange={(v) => updateNativeImage(activePageId, selectedNativeImage, { x: v })}
              />
              <ScrubNumberInput
                label="Y"
                value={selectedNativeImageEdit ? selectedNativeImageEdit.y : selectedNativeImage.y}
                onChange={(v) => updateNativeImage(activePageId, selectedNativeImage, { y: v })}
              />
              <ScrubNumberInput
                label="寬"
                min={8}
                value={
                  selectedNativeImageEdit ? selectedNativeImageEdit.width : selectedNativeImage.width
                }
                onChange={(v) => updateNativeImage(activePageId, selectedNativeImage, { width: v })}
              />
              <ScrubNumberInput
                label="高"
                min={8}
                value={
                  selectedNativeImageEdit
                    ? selectedNativeImageEdit.height
                    : selectedNativeImage.height
                }
                onChange={(v) =>
                  updateNativeImage(activePageId, selectedNativeImage, { height: v })
                }
              />
            </div>
          )}

          {selectedAddedText && (
            <div className="editor-status-metrics">
              <span className="editor-status-sep">|</span>
              <ScrubNumberInput
                label="X"
                value={selectedAddedText.x}
                onChange={(v) => updateAddedText(selectedAddedText.id, { x: v })}
              />
              <ScrubNumberInput
                label="Y"
                value={selectedAddedText.y}
                onChange={(v) => updateAddedText(selectedAddedText.id, { y: v })}
              />
              <ScrubNumberInput
                label="寬"
                min={20}
                value={selectedAddedText.width}
                onChange={(v) => updateAddedText(selectedAddedText.id, { width: v })}
              />
              <ScrubNumberInput
                label="高"
                min={16}
                value={selectedAddedText.height}
                onChange={(v) => updateAddedText(selectedAddedText.id, { height: v })}
              />
              <ScrubNumberInput
                label="角度"
                min={-360}
                max={360}
                step={1}
                precision={0}
                unit="°"
                value={selectedAddedText.rotation}
                onChange={(v) => updateAddedText(selectedAddedText.id, { rotation: v })}
              />
            </div>
          )}

          {selectedAddedImage && (
            <div className="editor-status-metrics">
              <span className="editor-status-sep">|</span>
              <ScrubNumberInput
                label="X"
                value={selectedAddedImage.x}
                onChange={(v) => updateAddedImage(selectedAddedImage.id, { x: v })}
              />
              <ScrubNumberInput
                label="Y"
                value={selectedAddedImage.y}
                onChange={(v) => updateAddedImage(selectedAddedImage.id, { y: v })}
              />
              <ScrubNumberInput
                label="寬"
                min={10}
                value={selectedAddedImage.width}
                onChange={(v) => updateAddedImage(selectedAddedImage.id, { width: v })}
              />
              <ScrubNumberInput
                label="高"
                min={10}
                value={selectedAddedImage.height}
                onChange={(v) => updateAddedImage(selectedAddedImage.id, { height: v })}
              />
              <ScrubNumberInput
                label="角度"
                min={-360}
                max={360}
                step={1}
                precision={0}
                unit="°"
                value={selectedAddedImage.rotation}
                onChange={(v) => updateAddedImage(selectedAddedImage.id, { rotation: v })}
              />
            </div>
          )}

          {selectedAddedShape && (
            <div className="editor-status-metrics">
              <span className="editor-status-sep">|</span>
              <ScrubNumberInput
                label="X"
                value={selectedAddedShape.x}
                onChange={(v) => updateAddedShape(selectedAddedShape.id, { x: v })}
              />
              <ScrubNumberInput
                label="Y"
                value={selectedAddedShape.y}
                onChange={(v) => updateAddedShape(selectedAddedShape.id, { y: v })}
              />
              <ScrubNumberInput
                label="寬"
                min={selectedAddedShape.kind === "line" ? undefined : 4}
                value={selectedAddedShape.width}
                onChange={(v) => updateAddedShape(selectedAddedShape.id, { width: v })}
              />
              <ScrubNumberInput
                label="高"
                min={selectedAddedShape.kind === "line" ? undefined : 4}
                value={selectedAddedShape.height}
                onChange={(v) => updateAddedShape(selectedAddedShape.id, { height: v })}
              />
              <ScrubNumberInput
                label="角度"
                min={-360}
                max={360}
                step={1}
                precision={0}
                unit="°"
                value={selectedAddedShape.rotation}
                onChange={(v) => updateAddedShape(selectedAddedShape.id, { rotation: v })}
              />
            </div>
          )}

          {selectedAddedAnnotation && (
            <div className="editor-status-metrics">
              <span className="editor-status-sep">|</span>
              <ScrubNumberInput
                label="X"
                value={selectedAddedAnnotation.x}
                onChange={(v) => updateAddedAnnotation(selectedAddedAnnotation.id, { x: v })}
              />
              <ScrubNumberInput
                label="Y"
                value={selectedAddedAnnotation.y}
                onChange={(v) => updateAddedAnnotation(selectedAddedAnnotation.id, { y: v })}
              />
              <ScrubNumberInput
                label="寬"
                min={16}
                value={selectedAddedAnnotation.width}
                onChange={(v) => updateAddedAnnotation(selectedAddedAnnotation.id, { width: v })}
              />
              <ScrubNumberInput
                label="高"
                min={16}
                value={selectedAddedAnnotation.height}
                onChange={(v) => updateAddedAnnotation(selectedAddedAnnotation.id, { height: v })}
              />
            </div>
          )}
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
