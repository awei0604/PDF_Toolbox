import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import type {
  PdfFileMeta,
  SplitFinishedEvent,
  SplitModeKey,
  SplitModePayload,
  SplitOutputItem,
  SplitProgressEvent,
} from "../types";
import { useAppStore } from "./useAppStore";

interface SplitState {
  splitFile: PdfFileMeta | null;
  inspectingSplit: boolean;
  splitMode: SplitModeKey;
  splitRangeSpec: string;
  splitExtractSpec: string;
  splitEveryN: number;
  splitOutputDir: string | null;
  activeSplitJobId: string | null;
  splitProgress: { completed: number; total: number; currentLabel: string } | null;
  splitOutputs: SplitOutputItem[];
  splitCancelled: boolean;
  splitError: string | null;

  setSplitPath: (path: string) => Promise<void>;
  clearSplitFile: () => void;
  setSplitMode: (mode: SplitModeKey) => void;
  setSplitRangeSpec: (spec: string) => void;
  setSplitExtractSpec: (spec: string) => void;
  setSplitEveryN: (n: number) => void;
  setSplitOutputDir: (dir: string | null) => void;
  startSplit: () => Promise<void>;
  cancelSplit: () => Promise<void>;
  handleSplitProgress: (event: SplitProgressEvent) => void;
  handleSplitFinished: (event: SplitFinishedEvent) => void;
}

export const useSplitStore = create<SplitState>((set, get) => ({
  splitFile: null,
  inspectingSplit: false,
  splitMode: "eachPage",
  splitRangeSpec: "",
  splitExtractSpec: "",
  splitEveryN: 2,
  splitOutputDir: null,
  activeSplitJobId: null,
  splitProgress: null,
  splitOutputs: [],
  splitCancelled: false,
  splitError: null,

  setSplitPath: async (path) => {
    if (!path.toLowerCase().endsWith(".pdf")) {
      set({ splitError: "請選取副檔名為 .pdf 的檔案。" });
      return;
    }

    set({
      inspectingSplit: true,
      splitError: null,
      splitOutputs: [],
      splitCancelled: false,
      splitProgress: null,
    });

    try {
      const inspected = await invoke<PdfFileMeta[]>("inspect_pdf_files", {
        paths: [path],
      });
      const meta = inspected[0];
      if (!meta) {
        set({ inspectingSplit: false, splitError: "無法讀取檔案資訊。" });
        return;
      }
      set({
        inspectingSplit: false,
        splitFile: meta,
        splitError: meta.error,
      });
    } catch (err) {
      set({
        inspectingSplit: false,
        splitError: err instanceof Error ? err.message : String(err),
      });
    }
  },

  clearSplitFile: () =>
    set({
      splitFile: null,
      splitOutputs: [],
      splitCancelled: false,
      splitProgress: null,
      splitError: null,
    }),

  setSplitMode: (mode) =>
    set({ splitMode: mode, splitError: null, splitOutputs: [], splitCancelled: false }),
  setSplitRangeSpec: (spec) => set({ splitRangeSpec: spec, splitError: null }),
  setSplitExtractSpec: (spec) => set({ splitExtractSpec: spec, splitError: null }),
  setSplitEveryN: (n) => set({ splitEveryN: n, splitError: null }),
  setSplitOutputDir: (dir) => set({ splitOutputDir: dir, splitError: null }),

  startSplit: async () => {
    const state = get();
    if (state.activeSplitJobId) return;
    if (!state.splitFile || state.splitFile.error || !state.splitFile.pageCount) {
      set({ splitError: "請先選取有效的 PDF 檔案。" });
      return;
    }

    let modePayload: SplitModePayload;
    switch (state.splitMode) {
      case "eachPage":
        modePayload = { mode: "eachPage" };
        break;
      case "ranges":
        modePayload = { mode: "ranges", spec: state.splitRangeSpec };
        break;
      case "everyNPages":
        modePayload = { mode: "everyNPages", every: state.splitEveryN };
        break;
      case "extractPages":
        modePayload = { mode: "extractPages", spec: state.splitExtractSpec };
        break;
    }

    const jobId = crypto.randomUUID();
    const effectiveOutputDir =
      state.splitOutputDir ?? useAppStore.getState().defaultOutputDir;

    set({
      activeSplitJobId: jobId,
      splitError: null,
      splitOutputs: [],
      splitCancelled: false,
      splitProgress: null,
    });

    try {
      await invoke<string>("start_split_job", {
        request: {
          jobId,
          inputPath: state.splitFile.path,
          mode: modePayload,
          outputDir: effectiveOutputDir,
        },
      });
    } catch (err) {
      set({
        activeSplitJobId: null,
        splitError: err instanceof Error ? err.message : String(err),
      });
    }
  },

  cancelSplit: async () => {
    const jobId = get().activeSplitJobId;
    if (!jobId) return;
    try {
      await invoke<boolean>("cancel_task", { taskId: jobId });
    } catch (err) {
      set({ splitError: err instanceof Error ? err.message : String(err) });
    }
  },

  handleSplitProgress: (event) => {
    set((state) => {
      if (state.activeSplitJobId && state.activeSplitJobId !== event.jobId) {
        return state;
      }
      return {
        splitProgress: {
          completed: event.completed,
          total: event.total,
          currentLabel: event.currentLabel,
        },
      };
    });
  },

  handleSplitFinished: (event) => {
    set((state) => {
      if (state.activeSplitJobId && state.activeSplitJobId !== event.jobId) {
        return state;
      }

      const firstOk = event.outputs.find((o) => o.outputPath !== null);
      if (firstOk && firstOk.outputPath && state.splitFile) {
        const okCount = event.outputs.filter((o) => o.outputPath !== null).length;
        useAppStore.getState().recordRecentTask({
          id: event.jobId,
          timestamp: new Date().toISOString(),
          tool: "split",
          fileName: state.splitFile.name,
          detail: `分割 · 輸出 ${okCount} 個檔案`,
          outputPath: firstOk.outputPath,
        });
      }

      return {
        activeSplitJobId: null,
        splitProgress: null,
        splitOutputs: event.outputs,
        splitCancelled: event.cancelled,
        splitError: event.error,
      };
    });
  },
}));
