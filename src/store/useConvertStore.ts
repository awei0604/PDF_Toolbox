import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import type { RenderTask } from "pdfjs-dist";
import type { TextItem } from "pdfjs-dist/types/src/display/api";
import type {
  ConvertImageItem,
  ConvertTabKey,
  EngineStatus,
  ImageFileMeta,
  ImageOutputFormat,
  ImagePdfPageLayout,
  ImagesToPdfFinishedEvent,
  ImagesToPdfProgressEvent,
  OfficeConvertBatchFinishedEvent,
  OfficeConvertItem,
  OfficeConvertProgressEvent,
  OfficeFileMeta,
  PreviewDocMeta,
  SavedConvertFile,
} from "../types";
import { expandPageSpecToNumbers } from "../utils/pageRange";
import { acquirePdfDocument, releasePdfDocument } from "../utils/pdfDocCache";
import { useAppStore } from "./useAppStore";

let localCancelRequested = false;
let activeCanvasRenderTask: RenderTask | null = null;

function extractLinesFromTextItems(items: unknown[]): string {
  const lines: string[] = [];
  let currentLine = "";
  let lastY: number | null = null;

  for (const raw of items) {
    if (!raw || typeof raw !== "object" || !("str" in raw)) continue;
    const item = raw as TextItem;
    const text = item.str ?? "";
    const y = Array.isArray(item.transform) ? Number(item.transform[5]) : null;

    if (
      lastY !== null &&
      y !== null &&
      Math.abs(y - lastY) > 3 &&
      currentLine.length > 0
    ) {
      lines.push(currentLine.trimEnd());
      currentLine = "";
    }

    currentLine += text;
    lastY = y;

    if (item.hasEOL) {
      lines.push(currentLine.trimEnd());
      currentLine = "";
      lastY = null;
    }
  }

  if (currentLine.trim().length > 0) {
    lines.push(currentLine.trimEnd());
  }

  return lines.join("\r\n").trim();
}

interface ConvertState {
  tab: ConvertTabKey;
  outputDir: string | null;

  // Shared PDF source for PDF -> Images & PDF -> TXT
  pdfSource: PreviewDocMeta | null;
  openingPdf: boolean;

  // PDF -> PNG / JPG settings & results
  imageFormat: ImageOutputFormat;
  dpi: number;
  jpgQuality: number;
  pageScope: "all" | "range";
  pageRangeSpec: string;
  imageOutputs: SavedConvertFile[];

  // PDF -> TXT settings & results
  txtOutputName: string;
  includePageHeaders: boolean;
  txtResult: {
    file: SavedConvertFile;
    pagesWithText: number;
    totalPages: number;
    charCount: number;
  } | null;

  // PNG / JPG -> PDF settings & results
  imageItems: ConvertImageItem[];
  inspectingImages: boolean;
  pdfLayout: ImagePdfPageLayout;
  pdfMarginPt: number;
  pdfOutputName: string;
  activeRustJobId: string | null;
  pdfResult: { outputPath: string; pageCount: number; sizeBytes: number } | null;

  // Office (Word / PowerPoint) -> PDF
  officeItems: OfficeConvertItem[];
  officeEngine: EngineStatus | null;
  checkingOfficeEngine: boolean;
  inspectingOffice: boolean;
  activeOfficeBatchId: string | null;
  officeSummary: { succeeded: number; failed: number; skipped: number; cancelled: boolean } | null;

  // Execution progress & error
  isRunningLocal: boolean;
  progress: { completed: number; total: number; label: string } | null;
  cancelled: boolean;
  error: string | null;

  setTab: (tab: ConvertTabKey) => void;
  setOutputDir: (dir: string | null) => void;

  openPdfSource: (path: string) => Promise<void>;
  clearPdfSource: () => Promise<void>;

  setImageFormat: (fmt: ImageOutputFormat) => void;
  setDpi: (dpi: number) => void;
  setJpgQuality: (q: number) => void;
  setPageScope: (scope: "all" | "range") => void;
  setPageRangeSpec: (spec: string) => void;
  startPdfToImages: () => Promise<void>;

  setTxtOutputName: (name: string) => void;
  setIncludePageHeaders: (inc: boolean) => void;
  startPdfToTxt: () => Promise<void>;

  addImagePaths: (paths: string[]) => Promise<void>;
  moveImageItem: (index: number, direction: -1 | 1) => void;
  removeImageItem: (id: string) => void;
  clearImageItems: () => void;
  setPdfLayout: (layout: ImagePdfPageLayout) => void;
  setPdfMarginPt: (margin: number) => void;
  setPdfOutputName: (name: string) => void;
  startImagesToPdf: () => Promise<void>;
  handleImagesProgress: (event: ImagesToPdfProgressEvent) => void;
  handleImagesFinished: (event: ImagesToPdfFinishedEvent) => void;

  refreshOfficeEngine: () => Promise<void>;
  addOfficePaths: (paths: string[]) => Promise<void>;
  removeOfficeItem: (id: string) => void;
  clearOfficeItems: () => void;
  startOfficeToPdfBatch: () => Promise<void>;
  handleOfficeProgress: (event: OfficeConvertProgressEvent) => void;
  handleOfficeBatchFinished: (event: OfficeConvertBatchFinishedEvent) => void;

  cancelActiveConversion: () => Promise<void>;
}

export const useConvertStore = create<ConvertState>((set, get) => ({
  tab: "pdfToImages",
  outputDir: null,

  pdfSource: null,
  openingPdf: false,

  imageFormat: "png",
  dpi: 150,
  jpgQuality: 85,
  pageScope: "all",
  pageRangeSpec: "",
  imageOutputs: [],

  txtOutputName: "",
  includePageHeaders: true,
  txtResult: null,

  imageItems: [],
  inspectingImages: false,
  pdfLayout: "a4Auto",
  pdfMarginPt: 24,
  pdfOutputName: "",
  activeRustJobId: null,
  pdfResult: null,

  officeItems: [],
  officeEngine: null,
  checkingOfficeEngine: false,
  inspectingOffice: false,
  activeOfficeBatchId: null,
  officeSummary: null,

  isRunningLocal: false,
  progress: null,
  cancelled: false,
  error: null,

  setTab: (tab) => set({ tab, error: null, cancelled: false }),
  setOutputDir: (dir) => set({ outputDir: dir, error: null }),

  openPdfSource: async (path) => {
    if (!path.toLowerCase().endsWith(".pdf")) {
      set({ error: "請選取副檔名為 .pdf 的檔案。" });
      return;
    }

    const prev = get().pdfSource;
    set({
      openingPdf: true,
      error: null,
      cancelled: false,
      imageOutputs: [],
      txtResult: null,
    });

    try {
      const meta = await invoke<PreviewDocMeta>("open_preview_pdf", { path });
      if (prev && prev.docId !== meta.docId) {
        await releasePdfDocument(prev.docId);
        await invoke("release_preview_pdfs", { docIds: [prev.docId] });
      }
      set({
        pdfSource: meta,
        openingPdf: false,
        pageRangeSpec: meta.pageCount === 1 ? "1" : `1-${meta.pageCount}`,
        error: null,
      });
    } catch (err) {
      set({
        openingPdf: false,
        error: err instanceof Error ? err.message : String(err),
      });
    }
  },

  clearPdfSource: async () => {
    const prev = get().pdfSource;
    set({
      pdfSource: null,
      imageOutputs: [],
      txtResult: null,
      error: null,
      cancelled: false,
    });
    if (prev) {
      await releasePdfDocument(prev.docId);
      try {
        await invoke("release_preview_pdfs", { docIds: [prev.docId] });
      } catch {
        // Ignore cleanup errors.
      }
    }
  },

  setImageFormat: (fmt) => set({ imageFormat: fmt, error: null }),
  setDpi: (dpi) => set({ dpi: Math.max(72, Math.min(300, dpi)), error: null }),
  setJpgQuality: (q) => set({ jpgQuality: Math.max(30, Math.min(100, q)), error: null }),
  setPageScope: (scope) => set({ pageScope: scope, error: null }),
  setPageRangeSpec: (spec) => set({ pageRangeSpec: spec, error: null }),

  startPdfToImages: async () => {
    const state = get();
    if (state.isRunningLocal || state.activeRustJobId || !state.pdfSource) return;

    let targetPages: number[] = [];
    if (state.pageScope === "all") {
      for (let p = 1; p <= state.pdfSource.pageCount; p += 1) {
        targetPages.push(p);
      }
    } else {
      const parsed = expandPageSpecToNumbers(
        state.pageRangeSpec,
        state.pdfSource.pageCount,
      );
      if (parsed.error || parsed.pages.length === 0) {
        set({ error: parsed.error ?? "請輸入有效的頁碼範圍。" });
        return;
      }
      targetPages = parsed.pages;
    }

    localCancelRequested = false;
    const effectiveOutputDir =
      state.outputDir ?? useAppStore.getState().defaultOutputDir;
    const padWidth = Math.max(2, String(state.pdfSource.pageCount).length);
    const outputs: SavedConvertFile[] = [];

    set({
      isRunningLocal: true,
      error: null,
      cancelled: false,
      imageOutputs: [],
      progress: { completed: 0, total: targetPages.length, label: "準備渲染頁面..." },
    });

    const canvas = document.createElement("canvas");
    const ctx = canvas.getContext("2d", { alpha: state.imageFormat === "png" });

    if (!ctx) {
      set({ isRunningLocal: false, progress: null, error: "無法建立繪圖畫布。" });
      return;
    }

    try {
      const doc = await acquirePdfDocument(
        state.pdfSource.docId,
        state.pdfSource.sizeBytes,
      );

      for (let i = 0; i < targetPages.length; i += 1) {
        if (localCancelRequested) break;

        const pageNum = targetPages[i];
        set({
          progress: {
            completed: i,
            total: targetPages.length,
            label: `正在渲染第 ${pageNum} 頁`,
          },
        });

        const page = await doc.getPage(pageNum);
        if (localCancelRequested) {
          page.cleanup();
          break;
        }

        const scale = state.dpi / 72;
        const viewport = page.getViewport({ scale });
        canvas.width = Math.max(1, Math.round(viewport.width));
        canvas.height = Math.max(1, Math.round(viewport.height));

        if (state.imageFormat === "jpg") {
          ctx.fillStyle = "#ffffff";
          ctx.fillRect(0, 0, canvas.width, canvas.height);
        } else {
          ctx.clearRect(0, 0, canvas.width, canvas.height);
        }

        activeCanvasRenderTask = page.render({
          canvasContext: ctx,
          viewport,
          canvas,
        });
        await activeCanvasRenderTask.promise;
        activeCanvasRenderTask = null;
        page.cleanup();

        if (localCancelRequested) break;

        const dataUrl =
          state.imageFormat === "jpg"
            ? canvas.toDataURL("image/jpeg", state.jpgQuality / 100)
            : canvas.toDataURL("image/png");

        const suffix = `_p${String(pageNum).padStart(padWidth, "0")}`;
        const saved = await invoke<SavedConvertFile>("save_rendered_page_image", {
          request: {
            sourcePdfPath: state.pdfSource.path,
            outputDir: effectiveOutputDir,
            pageSuffix: suffix,
            format: state.imageFormat,
            dataBase64: dataUrl,
          },
        });

        outputs.push(saved);
        set({ imageOutputs: [...outputs] });
      }

      canvas.width = 1;
      canvas.height = 1;

      if (outputs.length > 0) {
        useAppStore.getState().recordRecentTask({
          id: crypto.randomUUID(),
          timestamp: new Date().toISOString(),
          tool: "convert",
          fileName: state.pdfSource.name,
          detail: `轉 ${state.imageFormat.toUpperCase()} · ${outputs.length} 張`,
          outputPath: outputs[0].outputPath,
        });
      }

      set({
        isRunningLocal: false,
        progress: null,
        cancelled: localCancelRequested,
      });
    } catch (err) {
      canvas.width = 1;
      canvas.height = 1;
      if (localCancelRequested) {
        set({ isRunningLocal: false, progress: null, cancelled: true });
      } else {
        set({
          isRunningLocal: false,
          progress: null,
          error: err instanceof Error ? err.message : String(err),
        });
      }
    }
  },

  setTxtOutputName: (name) => set({ txtOutputName: name, error: null }),
  setIncludePageHeaders: (inc) => set({ includePageHeaders: inc }),

  startPdfToTxt: async () => {
    const state = get();
    if (state.isRunningLocal || state.activeRustJobId || !state.pdfSource) return;

    localCancelRequested = false;
    const effectiveOutputDir =
      state.outputDir ?? useAppStore.getState().defaultOutputDir;

    set({
      isRunningLocal: true,
      error: null,
      cancelled: false,
      txtResult: null,
      progress: {
        completed: 0,
        total: state.pdfSource.pageCount,
        label: "正在讀取文字層...",
      },
    });

    try {
      const doc = await acquirePdfDocument(
        state.pdfSource.docId,
        state.pdfSource.sizeBytes,
      );

      const pageBlocks: string[] = [];
      let pagesWithText = 0;
      let charCount = 0;

      for (let p = 1; p <= state.pdfSource.pageCount; p += 1) {
        if (localCancelRequested) break;

        set({
          progress: {
            completed: p - 1,
            total: state.pdfSource.pageCount,
            label: `擷取第 ${p} 頁文字`,
          },
        });

        const page = await doc.getPage(p);
        const textContent = await page.getTextContent();
        page.cleanup();

        const pageText = extractLinesFromTextItems(textContent.items);
        if (pageText.length > 0) {
          pagesWithText += 1;
          charCount += pageText.length;
        }

        if (state.includePageHeaders && state.pdfSource.pageCount > 1) {
          pageBlocks.push(`--- 第 ${p} 頁 ---\r\n${pageText}`);
        } else if (pageText.length > 0) {
          pageBlocks.push(pageText);
        }
      }

      if (localCancelRequested) {
        set({ isRunningLocal: false, progress: null, cancelled: true });
        return;
      }

      if (charCount === 0) {
        set({
          isRunningLocal: false,
          progress: null,
          error:
            "此 PDF 未偵測到可擷取的內嵌文字層，可能為純圖片掃描檔（需另外使用 OCR 工具辨識）。",
        });
        return;
      }

      const fullText = pageBlocks.join("\r\n\r\n") + "\r\n";
      const saved = await invoke<SavedConvertFile>("save_extracted_text", {
        request: {
          sourcePdfPath: state.pdfSource.path,
          outputDir: effectiveOutputDir,
          outputName: state.txtOutputName.trim() || null,
          text: fullText,
        },
      });

      useAppStore.getState().recordRecentTask({
        id: crypto.randomUUID(),
        timestamp: new Date().toISOString(),
        tool: "convert",
        fileName: saved.fileName,
        outputBytes: saved.sizeBytes,
        detail: `PDF 轉 TXT · ${pagesWithText} 頁含文字`,
        outputPath: saved.outputPath,
      });

      set({
        isRunningLocal: false,
        progress: null,
        txtResult: {
          file: saved,
          pagesWithText,
          totalPages: state.pdfSource.pageCount,
          charCount,
        },
      });
    } catch (err) {
      if (localCancelRequested) {
        set({ isRunningLocal: false, progress: null, cancelled: true });
      } else {
        set({
          isRunningLocal: false,
          progress: null,
          error: err instanceof Error ? err.message : String(err),
        });
      }
    }
  },

  addImagePaths: async (paths) => {
    const imgPaths = paths.filter((p) => /\.(png|jpe?g)$/i.test(p));
    if (imgPaths.length === 0) {
      set({ error: "請選取 PNG 或 JPG 圖片檔案。" });
      return;
    }

    set({ inspectingImages: true, error: null, pdfResult: null });
    try {
      const inspected = await invoke<ImageFileMeta[]>("inspect_image_files", {
        paths: imgPaths,
      });

      const newItems: ConvertImageItem[] = inspected.map((m) => ({
        ...m,
        id: crypto.randomUUID(),
      }));

      set((state) => ({
        imageItems: [...state.imageItems, ...newItems],
        inspectingImages: false,
      }));
    } catch (err) {
      set({
        inspectingImages: false,
        error: err instanceof Error ? err.message : String(err),
      });
    }
  },

  moveImageItem: (index, direction) =>
    set((state) => {
      const target = index + direction;
      if (target < 0 || target >= state.imageItems.length) return state;
      const next = [...state.imageItems];
      const [moved] = next.splice(index, 1);
      next.splice(target, 0, moved);
      return { imageItems: next, pdfResult: null };
    }),

  removeImageItem: (id) =>
    set((state) => ({
      imageItems: state.imageItems.filter((item) => item.id !== id),
      pdfResult: null,
    })),

  clearImageItems: () =>
    set({ imageItems: [], pdfResult: null, error: null }),

  setPdfLayout: (layout) => set({ pdfLayout: layout, pdfResult: null }),
  setPdfMarginPt: (margin) => set({ pdfMarginPt: margin, pdfResult: null }),
  setPdfOutputName: (name) => set({ pdfOutputName: name, error: null }),

  startImagesToPdf: async () => {
    const state = get();
    if (state.activeRustJobId || state.isRunningLocal) return;

    const invalid = state.imageItems.find((item) => item.error !== null);
    if (invalid) {
      set({ error: `請先移除無法讀取的圖片：「${invalid.name}」。` });
      return;
    }

    if (state.imageItems.length === 0) {
      set({ error: "請至少選取 1 張有效的 PNG 或 JPG 圖片。" });
      return;
    }

    const jobId = crypto.randomUUID();
    const effectiveOutputDir =
      state.outputDir ?? useAppStore.getState().defaultOutputDir;

    set({
      activeRustJobId: jobId,
      error: null,
      cancelled: false,
      pdfResult: null,
      progress: {
        completed: 0,
        total: state.imageItems.length,
        label: "正在轉換圖片為 PDF...",
      },
    });

    try {
      await invoke<string>("start_images_to_pdf_job", {
        request: {
          jobId,
          inputPaths: state.imageItems.map((i) => i.path),
          layout: state.pdfLayout,
          marginPt: state.pdfLayout === "fitImage" ? 0 : state.pdfMarginPt,
          outputDir: effectiveOutputDir,
          outputName: state.pdfOutputName.trim() || null,
        },
      });
    } catch (err) {
      set({
        activeRustJobId: null,
        progress: null,
        error: err instanceof Error ? err.message : String(err),
      });
    }
  },

  handleImagesProgress: (event) => {
    if (get().activeRustJobId !== event.jobId) return;
    set({
      progress: {
        completed: event.completed,
        total: event.total,
        label: `正在寫入第 ${event.completed} / ${event.total} 張圖片`,
      },
    });
  },

  handleImagesFinished: (event) => {
    const state = get();
    if (state.activeRustJobId !== event.jobId) return;

    if (
      event.status === "success" &&
      event.outputPath &&
      event.pageCount !== null &&
      event.sizeBytes !== null
    ) {
      const fileName = event.outputPath.split(/[\\/]/).pop() ?? "images.pdf";
      useAppStore.getState().recordRecentTask({
        id: event.jobId,
        timestamp: new Date().toISOString(),
        tool: "convert",
        fileName,
        outputBytes: event.sizeBytes,
        detail: `圖片轉 PDF · 共 ${event.pageCount} 頁`,
        outputPath: event.outputPath,
      });

      set({
        activeRustJobId: null,
        progress: null,
        pdfResult: {
          outputPath: event.outputPath,
          pageCount: event.pageCount,
          sizeBytes: event.sizeBytes,
        },
        error: null,
      });
      return;
    }

    if (event.status === "cancelled") {
      set({
        activeRustJobId: null,
        progress: null,
        cancelled: true,
      });
      return;
    }

    set({
      activeRustJobId: null,
      progress: null,
      error: event.error ?? "圖片轉 PDF 失敗。",
    });
  },

  refreshOfficeEngine: async () => {
    set({ checkingOfficeEngine: true });
    try {
      const status = await invoke<EngineStatus>("inspect_office_engine");
      set({ officeEngine: status, checkingOfficeEngine: false });
    } catch (err) {
      set({
        officeEngine: {
          id: "libreoffice",
          name: "LibreOffice",
          available: false,
          version: null,
          executablePath: null,
          license: "MPL-2.0",
          bundled: false,
          note: String(err),
        },
        checkingOfficeEngine: false,
      });
    }
  },

  addOfficePaths: async (paths: string[]) => {
    if (paths.length === 0) return;
    set({ inspectingOffice: true, error: null, officeSummary: null, cancelled: false });
    try {
      const metas = await invoke<OfficeFileMeta[]>("inspect_office_files", { paths });
      const existing = new Set(get().officeItems.map((i) => i.path.toLowerCase()));
      const additions: OfficeConvertItem[] = metas
        .filter((m) => !existing.has(m.path.toLowerCase()))
        .map((m) => ({
          id: crypto.randomUUID(),
          path: m.path,
          name: m.name,
          sizeBytes: m.sizeBytes,
          docKind: m.docKind,
          status: m.error ? "invalid" : "ready",
          stage: null,
          outputPath: null,
          outputBytes: null,
          pageCount: null,
          errorCategory: m.errorCategory,
          error: m.error,
          suggestion: m.suggestion,
        }));
      set((s) => ({
        officeItems: [...s.officeItems, ...additions],
        inspectingOffice: false,
      }));
    } catch (err) {
      set({
        inspectingOffice: false,
        error: err instanceof Error ? err.message : String(err),
      });
    }
  },

  removeOfficeItem: (id: string) =>
    set((s) => ({
      officeItems: s.officeItems.filter((item) => item.id !== id),
      officeSummary: null,
    })),

  clearOfficeItems: () => set({ officeItems: [], officeSummary: null, error: null, cancelled: false }),

  startOfficeToPdfBatch: async () => {
    const state = get();
    if (state.activeOfficeBatchId || state.isRunningLocal || state.activeRustJobId) return;
    const runnable = state.officeItems.filter((i) => i.status !== "invalid");
    if (runnable.length === 0) {
      set({ error: "清單中沒有可轉換的有效 Word / PowerPoint 檔案。" });
      return;
    }

    const batchId = crypto.randomUUID();
    const effectiveDir = state.outputDir ?? useAppStore.getState().defaultOutputDir;

    set((s) => ({
      activeOfficeBatchId: batchId,
      officeSummary: null,
      cancelled: false,
      error: null,
      progress: { completed: 0, total: runnable.length, label: "Office 轉 PDF" },
      officeItems: s.officeItems.map((it) =>
        it.status === "invalid"
          ? it
          : {
              ...it,
              status: "ready",
              stage: "等待轉換",
              outputPath: null,
              outputBytes: null,
              pageCount: null,
              errorCategory: null,
              error: null,
              suggestion: null,
            },
      ),
    }));

    try {
      await invoke<string>("start_office_to_pdf_batch", {
        request: {
          batchId,
          files: runnable.map((it) => ({ id: it.id, path: it.path })),
          outputDir: effectiveDir,
        },
      });
    } catch (err) {
      set({
        activeOfficeBatchId: null,
        progress: null,
        error: err instanceof Error ? err.message : String(err),
      });
    }
  },

  handleOfficeProgress: (event: OfficeConvertProgressEvent) => {
    if (event.batchId !== get().activeOfficeBatchId) return;
    set((s) => {
      const nextItems = s.officeItems.map((it) =>
        it.id === event.itemId
          ? {
              ...it,
              status: event.status,
              stage: event.stage,
              outputPath: event.outputPath ?? it.outputPath,
              outputBytes: event.outputBytes ?? it.outputBytes,
              pageCount: event.pageCount ?? it.pageCount,
              errorCategory: event.errorCategory,
              error: event.error,
              suggestion: event.suggestion,
            }
          : it,
      );
      const doneCount = nextItems.filter(
        (i) => i.status === "success" || i.status === "error" || i.status === "cancelled",
      ).length;
      const total = nextItems.filter((i) => i.status !== "invalid").length;
      return {
        officeItems: nextItems,
        progress: { completed: doneCount, total, label: "Office 轉 PDF" },
      };
    });

    if (event.status === "success" && event.outputPath) {
      const item = get().officeItems.find((i) => i.id === event.itemId);
      const fileName = event.outputPath.split(/[\\/]/).pop() ?? "converted.pdf";
      useAppStore.getState().recordRecentTask({
        id: `${event.batchId}-${event.itemId}`,
        timestamp: new Date().toISOString(),
        tool: "convert",
        fileName,
        originalBytes: item?.sizeBytes,
        outputBytes: event.outputBytes ?? undefined,
        detail: `${item?.docKind === "powerpoint" ? "PPT" : "Word"} 轉 PDF · 共 ${event.pageCount ?? 0} 頁`,
        outputPath: event.outputPath,
      });
    }
  },

  handleOfficeBatchFinished: (event: OfficeConvertBatchFinishedEvent) => {
    if (event.batchId !== get().activeOfficeBatchId) return;
    set({
      activeOfficeBatchId: null,
      progress: null,
      cancelled: event.cancelled,
      officeSummary: {
        succeeded: event.succeeded,
        failed: event.failed,
        skipped: event.skipped,
        cancelled: event.cancelled,
      },
    });
  },

  cancelActiveConversion: async () => {
    const state = get();
    if (state.isRunningLocal) {
      localCancelRequested = true;
      activeCanvasRenderTask?.cancel();
    }
    if (state.activeRustJobId) {
      try {
        await invoke<boolean>("cancel_task", { taskId: state.activeRustJobId });
      } catch {
        // Ignore cancel RPC errors.
      }
    }
    if (state.activeOfficeBatchId) {
      try {
        await invoke<boolean>("cancel_task", { taskId: state.activeOfficeBatchId });
      } catch {
        // Ignore cancel RPC errors.
      }
    }
  },
}));
