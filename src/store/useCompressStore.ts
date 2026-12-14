import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import type {
  BatchFinishedEvent,
  CompressionFileItem,
  CompressionModeKey,
  CompressionModePayload,
  CompressionProgressEvent,
  PdfFileMeta,
} from "../types";
import { loadPersistedSettings, useAppStore } from "./useAppStore";

interface CompressState {
  files: CompressionFileItem[];
  inspectingFiles: boolean;
  mode: CompressionModeKey;
  customDpi: number;
  customJpegQuality: number;
  outputDir: string | null;
  activeBatchId: string | null;
  batchError: string | null;

  syncAvailableEngines: (gsAvailable: boolean) => void;
  addPdfPaths: (paths: string[]) => Promise<void>;
  removeFile: (id: string) => void;
  clearFiles: () => void;
  setMode: (mode: CompressionModeKey) => void;
  setCustomDpi: (dpi: number) => void;
  setCustomJpegQuality: (q: number) => void;
  setOutputDir: (dir: string | null) => void;
  startCompression: () => Promise<void>;
  cancelCompression: () => Promise<void>;
  handleProgressEvent: (event: CompressionProgressEvent) => void;
  handleBatchFinished: (event: BatchFinishedEvent) => void;
}

const initialSettings = loadPersistedSettings();

export const useCompressStore = create<CompressState>((set, get) => ({
  files: [],
  inspectingFiles: false,
  mode: initialSettings.defaultCompressionMode,
  customDpi: 120,
  customJpegQuality: 75,
  outputDir: null,
  activeBatchId: null,
  batchError: null,

  syncAvailableEngines: (gsAvailable) =>
    set((state) =>
      !gsAvailable && state.mode !== "structureOnly" ? { mode: "structureOnly" } : state,
    ),

  addPdfPaths: async (paths) => {
    const pdfPaths = paths.filter((p) => p.toLowerCase().endsWith(".pdf"));
    if (pdfPaths.length === 0) {
      set({ batchError: "請選取副檔名為 .pdf 的檔案。" });
      return;
    }

    const existingPaths = new Set(get().files.map((f) => f.path.toLowerCase()));
    const uniqueNew = pdfPaths.filter((p) => !existingPaths.has(p.toLowerCase()));
    if (uniqueNew.length === 0) return;

    set({ inspectingFiles: true, batchError: null });
    try {
      const inspected = await invoke<PdfFileMeta[]>("inspect_pdf_files", {
        paths: uniqueNew,
      });

      const newItems: CompressionFileItem[] = inspected.map((meta) => ({
        id: crypto.randomUUID(),
        path: meta.path,
        name: meta.name,
        sizeBytes: meta.sizeBytes,
        pageCount: meta.pageCount,
        encrypted: meta.encrypted,
        status: meta.error ? "invalid" : "ready",
        stage: meta.error ? "無法處理" : "待處理",
        outputBytes: null,
        savedBytes: null,
        savedPercent: null,
        reduced: null,
        outputPath: null,
        error: meta.error,
      }));

      set((state) => ({
        files: [...state.files, ...newItems],
        inspectingFiles: false,
      }));
    } catch (err) {
      set({
        inspectingFiles: false,
        batchError: err instanceof Error ? err.message : String(err),
      });
    }
  },

  removeFile: (id) =>
    set((state) => ({
      files: state.files.filter((f) => f.id !== id),
    })),

  clearFiles: () => set({ files: [], batchError: null }),
  setMode: (mode) => set({ mode, batchError: null }),
  setCustomDpi: (dpi) => set({ customDpi: Math.min(300, Math.max(50, dpi)) }),
  setCustomJpegQuality: (q) => set({ customJpegQuality: Math.min(95, Math.max(30, q)) }),
  setOutputDir: (dir) => set({ outputDir: dir, batchError: null }),

  startCompression: async () => {
    const state = get();
    if (state.activeBatchId) return;

    const runnable = state.files.filter(
      (f) =>
        f.status === "ready" ||
        f.status === "error" ||
        f.status === "cancelled" ||
        f.status === "success",
    );
    if (runnable.length === 0) {
      set({ batchError: "清單中沒有可處理的有效 PDF 檔案。" });
      return;
    }

    let modePayload: CompressionModePayload;
    switch (state.mode) {
      case "structureOnly":
        modePayload = { mode: "structureOnly" };
        break;
      case "light":
        modePayload = { mode: "light" };
        break;
      case "standard":
        modePayload = { mode: "standard" };
        break;
      case "strong":
        modePayload = { mode: "strong" };
        break;
      case "custom":
        modePayload = {
          mode: "custom",
          dpi: state.customDpi,
          jpegQuality: state.customJpegQuality,
        };
        break;
    }

    // Set batchId synchronously BEFORE invoke so fast background events never race ahead.
    const batchId = crypto.randomUUID();
    const effectiveOutputDir = state.outputDir ?? useAppStore.getState().defaultOutputDir;
    const runnableIds = new Set(runnable.map((f) => f.id));

    set((prev) => ({
      activeBatchId: batchId,
      batchError: null,
      files: prev.files.map((f) =>
        runnableIds.has(f.id)
          ? {
              ...f,
              status: "ready",
              stage: "排隊中",
              outputBytes: null,
              savedBytes: null,
              savedPercent: null,
              reduced: null,
              outputPath: null,
              error: null,
            }
          : f,
      ),
    }));

    try {
      await invoke<string>("start_compression_batch", {
        request: {
          batchId,
          items: runnable.map((f) => ({ id: f.id, inputPath: f.path })),
          mode: modePayload,
          outputDir: effectiveOutputDir,
        },
      });
    } catch (err) {
      set({
        activeBatchId: null,
        batchError: err instanceof Error ? err.message : String(err),
      });
    }
  },

  cancelCompression: async () => {
    const batchId = get().activeBatchId;
    if (!batchId) return;
    try {
      await invoke<boolean>("cancel_task", { taskId: batchId });
    } catch (err) {
      set({ batchError: err instanceof Error ? err.message : String(err) });
    }
  },

  handleProgressEvent: (event) => {
    set((state) => {
      if (state.activeBatchId && event.batchId !== state.activeBatchId) {
        return state;
      }

      const nextFiles = state.files.map((f) => {
        if (f.id !== event.itemId) return f;

        if (
          event.status === "success" &&
          event.outputBytes !== null &&
          event.outputPath !== null &&
          event.reduced !== null
        ) {
          useAppStore.getState().recordRecentTask({
            id: `${event.batchId}-${f.id}`,
            timestamp: new Date().toISOString(),
            tool: "compress",
            fileName: f.name,
            originalBytes: event.originalBytes,
            outputBytes: event.outputBytes,
            reduced: event.reduced,
            outputPath: event.outputPath,
          });
        }

        return {
          ...f,
          status: event.status,
          stage: event.stage,
          outputBytes: event.outputBytes,
          savedBytes: event.savedBytes,
          savedPercent: event.savedPercent,
          reduced: event.reduced,
          outputPath: event.outputPath,
          error: event.error,
        };
      });

      return { files: nextFiles };
    });
  },

  handleBatchFinished: (event) => {
    set((state) => {
      if (state.activeBatchId !== event.batchId) return state;
      return { activeBatchId: null };
    });
  },
}));
