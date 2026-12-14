import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import type {
  BatchFinishedEvent,
  CompressionFileItem,
  CompressionModeKey,
  CompressionModePayload,
  CompressionProgressEvent,
  MergeFileItem,
  MergeFinishedEvent,
  MergeResultSummary,
  NavPage,
  PdfFileMeta,
  RecentTaskRecord,
  SplitFinishedEvent,
  SplitModeKey,
  SplitModePayload,
  SplitOutputItem,
  SplitProgressEvent,
  SystemHealthResponse,
} from "../types";

const STORAGE_SETTINGS_KEY = "pdf-toolbox.settings.v1";
const STORAGE_RECENT_KEY = "pdf-toolbox.recent.v1";
const MAX_RECENT_TASKS = 12;

interface PersistedSettings {
  defaultOutputDir: string | null;
  defaultCompressionMode: CompressionModeKey;
}

function loadSettings(): PersistedSettings {
  try {
    const raw = localStorage.getItem(STORAGE_SETTINGS_KEY);
    if (!raw) {
      return { defaultOutputDir: null, defaultCompressionMode: "structureOnly" };
    }
    const parsed = JSON.parse(raw) as Partial<PersistedSettings>;
    return {
      defaultOutputDir:
        typeof parsed.defaultOutputDir === "string" ? parsed.defaultOutputDir : null,
      defaultCompressionMode: parsed.defaultCompressionMode ?? "structureOnly",
    };
  } catch {
    return { defaultOutputDir: null, defaultCompressionMode: "structureOnly" };
  }
}

function saveSettings(settings: PersistedSettings) {
  try {
    localStorage.setItem(STORAGE_SETTINGS_KEY, JSON.stringify(settings));
  } catch {
    // Ignore storage quota errors.
  }
}

function loadRecentTasks(): RecentTaskRecord[] {
  try {
    const raw = localStorage.getItem(STORAGE_RECENT_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? (parsed as RecentTaskRecord[]) : [];
  } catch {
    return [];
  }
}

function saveRecentTasks(records: RecentTaskRecord[]) {
  try {
    localStorage.setItem(STORAGE_RECENT_KEY, JSON.stringify(records));
  } catch {
    // Ignore storage quota errors.
  }
}

interface AppState {
  page: NavPage;
  health: SystemHealthResponse | null;
  healthError: string | null;
  loadingHealth: boolean;

  // Settings
  defaultOutputDir: string | null;
  defaultCompressionMode: CompressionModeKey;

  // Compression workspace
  files: CompressionFileItem[];
  inspectingFiles: boolean;
  mode: CompressionModeKey;
  customDpi: number;
  customJpegQuality: number;
  outputDir: string | null;
  activeBatchId: string | null;
  batchError: string | null;

  // Merge workspace
  mergeFiles: MergeFileItem[];
  inspectingMerge: boolean;
  mergeOutputDir: string | null;
  mergeOutputName: string;
  activeMergeJobId: string | null;
  mergeError: string | null;
  mergeResult: MergeResultSummary | null;

  // Split workspace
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

  // Local recent history
  recentTasks: RecentTaskRecord[];

  // General Actions
  setPage: (page: NavPage) => void;
  refreshHealth: () => Promise<void>;
  setDefaultOutputDir: (dir: string | null) => void;
  setDefaultCompressionMode: (mode: CompressionModeKey) => void;
  clearRecentTasks: () => void;

  // Compression Actions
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

  // Merge Actions
  addMergePaths: (paths: string[]) => Promise<void>;
  moveMergeFile: (index: number, direction: -1 | 1) => void;
  removeMergeFile: (id: string) => void;
  clearMergeFiles: () => void;
  setMergeOutputDir: (dir: string | null) => void;
  setMergeOutputName: (name: string) => void;
  startMerge: () => Promise<void>;
  cancelMerge: () => Promise<void>;
  handleMergeFinished: (event: MergeFinishedEvent) => void;

  // Split Actions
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

const initialSettings = loadSettings();

export const useAppStore = create<AppState>((set, get) => ({
  page: "home",
  health: null,
  healthError: null,
  loadingHealth: false,

  defaultOutputDir: initialSettings.defaultOutputDir,
  defaultCompressionMode: initialSettings.defaultCompressionMode,

  files: [],
  inspectingFiles: false,
  mode: initialSettings.defaultCompressionMode,
  customDpi: 120,
  customJpegQuality: 75,
  outputDir: initialSettings.defaultOutputDir,
  activeBatchId: null,
  batchError: null,

  mergeFiles: [],
  inspectingMerge: false,
  mergeOutputDir: initialSettings.defaultOutputDir,
  mergeOutputName: "",
  activeMergeJobId: null,
  mergeError: null,
  mergeResult: null,

  splitFile: null,
  inspectingSplit: false,
  splitMode: "eachPage",
  splitRangeSpec: "",
  splitExtractSpec: "",
  splitEveryN: 2,
  splitOutputDir: initialSettings.defaultOutputDir,
  activeSplitJobId: null,
  splitProgress: null,
  splitOutputs: [],
  splitCancelled: false,
  splitError: null,

  recentTasks: loadRecentTasks(),

  setPage: (page) => set({ page }),

  refreshHealth: async () => {
    set({ loadingHealth: true, healthError: null });
    try {
      const res = await invoke<SystemHealthResponse>("inspect_system_health");
      const gsAvailable = res.engines.some((e) => e.id === "ghostscript" && e.available);
      set((state) => {
        const nextMode =
          !gsAvailable && state.mode !== "structureOnly" ? "structureOnly" : state.mode;
        return {
          health: res,
          loadingHealth: false,
          mode: nextMode,
        };
      });
    } catch (err) {
      set({
        healthError: err instanceof Error ? err.message : String(err),
        loadingHealth: false,
      });
    }
  },

  setDefaultOutputDir: (dir) => {
    set((state) => {
      saveSettings({
        defaultOutputDir: dir,
        defaultCompressionMode: state.defaultCompressionMode,
      });
      return {
        defaultOutputDir: dir,
        outputDir: dir,
        mergeOutputDir: dir,
        splitOutputDir: dir,
      };
    });
  },

  setDefaultCompressionMode: (mode) => {
    set((state) => {
      saveSettings({
        defaultOutputDir: state.defaultOutputDir,
        defaultCompressionMode: mode,
      });
      return { defaultCompressionMode: mode, mode };
    });
  },

  clearRecentTasks: () => {
    saveRecentTasks([]);
    set({ recentTasks: [] });
  },

  /* Compression */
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

    const runnableIds = new Set(runnable.map((f) => f.id));
    set((prev) => ({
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
      const batchId = await invoke<string>("start_compression_batch", {
        request: {
          items: runnable.map((f) => ({ id: f.id, inputPath: f.path })),
          mode: modePayload,
          outputDir: state.outputDir,
        },
      });
      set({ activeBatchId: batchId });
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
      await invoke<boolean>("cancel_compression_batch", { batchId });
    } catch (err) {
      set({ batchError: err instanceof Error ? err.message : String(err) });
    }
  },

  handleProgressEvent: (event) => {
    set((state) => {
      if (state.activeBatchId && event.batchId !== state.activeBatchId) {
        return state;
      }

      let nextRecent = state.recentTasks;
      const nextFiles = state.files.map((f) => {
        if (f.id !== event.itemId) return f;

        if (
          event.status === "success" &&
          event.outputBytes !== null &&
          event.outputPath !== null &&
          event.reduced !== null
        ) {
          const record: RecentTaskRecord = {
            id: `${event.batchId}-${f.id}`,
            timestamp: new Date().toISOString(),
            tool: "compress",
            fileName: f.name,
            originalBytes: event.originalBytes,
            outputBytes: event.outputBytes,
            reduced: event.reduced,
            outputPath: event.outputPath,
          };
          nextRecent = [record, ...nextRecent.filter((r) => r.id !== record.id)].slice(
            0,
            MAX_RECENT_TASKS,
          );
          saveRecentTasks(nextRecent);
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

      return { files: nextFiles, recentTasks: nextRecent };
    });
  },

  handleBatchFinished: (event) => {
    set((state) => {
      if (state.activeBatchId !== event.batchId) return state;
      return { activeBatchId: null };
    });
  },

  /* Merge */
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
      set({
        mergeError: `請先移除無法處理的文件：「${invalid.name}」。`,
      });
      return;
    }

    if (state.mergeFiles.length < 2) {
      set({ mergeError: "請至少選取 2 份有效的 PDF 檔案。" });
      return;
    }

    set({ mergeError: null, mergeResult: null });
    try {
      const jobId = await invoke<string>("start_merge_job", {
        request: {
          inputPaths: state.mergeFiles.map((f) => f.path),
          outputDir: state.mergeOutputDir,
          outputName: state.mergeOutputName.trim() || null,
        },
      });
      set({ activeMergeJobId: jobId });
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
        const record: RecentTaskRecord = {
          id: event.jobId,
          timestamp: new Date().toISOString(),
          tool: "merge",
          fileName,
          outputBytes: event.sizeBytes,
          detail: `合併 · 共 ${event.pageCount} 頁`,
          outputPath: event.outputPath,
        };
        const nextRecent = [record, ...state.recentTasks].slice(0, MAX_RECENT_TASKS);
        saveRecentTasks(nextRecent);

        return {
          activeMergeJobId: null,
          mergeResult: {
            outputPath: event.outputPath,
            pageCount: event.pageCount,
            sizeBytes: event.sizeBytes,
          },
          mergeError: null,
          recentTasks: nextRecent,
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

  /* Split */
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
      if (meta.error) {
        set({
          inspectingSplit: false,
          splitFile: meta,
          splitError: meta.error,
        });
        return;
      }
      set({
        inspectingSplit: false,
        splitFile: meta,
        splitError: null,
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

    set({
      splitError: null,
      splitOutputs: [],
      splitCancelled: false,
      splitProgress: null,
    });

    try {
      const jobId = await invoke<string>("start_split_job", {
        request: {
          inputPath: state.splitFile.path,
          mode: modePayload,
          outputDir: state.splitOutputDir,
        },
      });
      set({ activeSplitJobId: jobId });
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
      let nextRecent = state.recentTasks;
      if (firstOk && firstOk.outputPath && state.splitFile) {
        const okCount = event.outputs.filter((o) => o.outputPath !== null).length;
        const record: RecentTaskRecord = {
          id: event.jobId,
          timestamp: new Date().toISOString(),
          tool: "split",
          fileName: state.splitFile.name,
          detail: `分割 · 輸出 ${okCount} 個檔案`,
          outputPath: firstOk.outputPath,
        };
        nextRecent = [record, ...state.recentTasks].slice(0, MAX_RECENT_TASKS);
        saveRecentTasks(nextRecent);
      }

      return {
        activeSplitJobId: null,
        splitProgress: null,
        splitOutputs: event.outputs,
        splitCancelled: event.cancelled,
        splitError: event.error,
        recentTasks: nextRecent,
      };
    });
  },
}));
