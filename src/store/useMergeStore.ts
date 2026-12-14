import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import type {
  MergeFileItem,
  MergeFinishedEvent,
  MergeResultSummary,
  PdfFileMeta,
} from "../types";
import { useAppStore } from "./useAppStore";

interface MergeState {
  mergeFiles: MergeFileItem[];
  inspectingMerge: boolean;
  mergeOutputDir: string | null;
  mergeOutputName: string;
  activeMergeJobId: string | null;
  mergeError: string | null;
  mergeResult: MergeResultSummary | null;

  addMergePaths: (paths: string[]) => Promise<void>;
  moveMergeFile: (index: number, direction: -1 | 1) => void;
  removeMergeFile: (id: string) => void;
  clearMergeFiles: () => void;
  setMergeOutputDir: (dir: string | null) => void;
  setMergeOutputName: (name: string) => void;
  startMerge: () => Promise<void>;
  cancelMerge: () => Promise<void>;
  handleMergeFinished: (event: MergeFinishedEvent) => void;
}

export const useMergeStore = create<MergeState>((set, get) => ({
  mergeFiles: [],
  inspectingMerge: false,
  mergeOutputDir: null,
  mergeOutputName: "",
  activeMergeJobId: null,
  mergeError: null,
  mergeResult: null,

  addMergePaths: async (paths) => {
    const pdfPaths = paths.filter((p) => p.toLowerCase().endsWith(".pdf"));
    if (pdfPaths.length === 0) {
      set({ mergeError: "請選取副檔名為 .pdf 的檔案。" });
      return;
    }

    set({ inspectingMerge: true, mergeError: null, mergeResult: null });
    try {
      const inspected = await invoke<PdfFileMeta[]>("inspect_pdf_files", {
        paths: pdfPaths,
      });

      const items: MergeFileItem[] = inspected.map((m) => ({
        id: crypto.randomUUID(),
        path: m.path,
        name: m.name,
        sizeBytes: m.sizeBytes,
        pageCount: m.pageCount,
        error: m.error,
      }));

      set((state) => ({
        mergeFiles: [...state.mergeFiles, ...items],
        inspectingMerge: false,
      }));
    } catch (err) {
      set({
        inspectingMerge: false,
        mergeError: err instanceof Error ? err.message : String(err),
      });
    }
  },

  moveMergeFile: (index, direction) =>
    set((state) => {
      const target = index + direction;
      if (target < 0 || target >= state.mergeFiles.length) return state;
      const next = [...state.mergeFiles];
      const [item] = next.splice(index, 1);
      next.splice(target, 0, item);
      return { mergeFiles: next, mergeResult: null };
    }),

  removeMergeFile: (id) =>
    set((state) => ({
      mergeFiles: state.mergeFiles.filter((f) => f.id !== id),
      mergeResult: null,
    })),

  clearMergeFiles: () =>
    set({ mergeFiles: [], mergeError: null, mergeResult: null }),

  setMergeOutputDir: (dir) => set({ mergeOutputDir: dir, mergeError: null }),
  setMergeOutputName: (name) => set({ mergeOutputName: name, mergeError: null }),

  startMerge: async () => {
    const state = get();
    if (state.activeMergeJobId) return;

    const invalid = state.mergeFiles.find((f) => f.error !== null);
    if (invalid) {
      set({ mergeError: `請先移除無法處理的文件：「${invalid.name}」。` });
      return;
    }

    if (state.mergeFiles.length < 2) {
      set({ mergeError: "請至少選取 2 份有效的 PDF 檔案。" });
      return;
    }

    const jobId = crypto.randomUUID();
    const effectiveOutputDir =
      state.mergeOutputDir ?? useAppStore.getState().defaultOutputDir;

    set({ activeMergeJobId: jobId, mergeError: null, mergeResult: null });
    try {
      await invoke<string>("start_merge_job", {
        request: {
          jobId,
          inputPaths: state.mergeFiles.map((f) => f.path),
          outputDir: effectiveOutputDir,
          outputName: state.mergeOutputName.trim() || null,
        },
      });
    } catch (err) {
      set({
        activeMergeJobId: null,
        mergeError: err instanceof Error ? err.message : String(err),
      });
    }
  },

  cancelMerge: async () => {
    const jobId = get().activeMergeJobId;
    if (!jobId) return;
    try {
      await invoke<boolean>("cancel_task", { taskId: jobId });
    } catch (err) {
      set({ mergeError: err instanceof Error ? err.message : String(err) });
    }
  },

  handleMergeFinished: (event) => {
    set((state) => {
      if (state.activeMergeJobId && state.activeMergeJobId !== event.jobId) {
        return state;
      }

      if (
        event.status === "success" &&
        event.outputPath &&
        event.pageCount !== null &&
        event.sizeBytes !== null
      ) {
        const fileName = event.outputPath.split(/[\\/]/).pop() ?? "merged.pdf";
        useAppStore.getState().recordRecentTask({
          id: event.jobId,
          timestamp: new Date().toISOString(),
          tool: "merge",
          fileName,
          outputBytes: event.sizeBytes,
          detail: `合併 · 共 ${event.pageCount} 頁`,
          outputPath: event.outputPath,
        });

        return {
          activeMergeJobId: null,
          mergeResult: {
            outputPath: event.outputPath,
            pageCount: event.pageCount,
            sizeBytes: event.sizeBytes,
          },
          mergeError: null,
        };
      }

      if (event.status === "cancelled") {
        return {
          activeMergeJobId: null,
          mergeError: "已取消合併任務。",
        };
      }

      return {
        activeMergeJobId: null,
        mergeError: event.error ?? "合併失敗。",
      };
    });
  },
}));
