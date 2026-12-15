import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import type {
  ManagedPageItem,
  PageComposeFinishedEvent,
  PageComposeResultSummary,
  PreviewDocMeta,
  RotationAngle,
} from "../types";
import { expandPageSpecToNumbers } from "../utils/pageRange";
import { releaseAllPdfDocuments, releasePdfDocument } from "../utils/pdfDocCache";
import { useAppStore } from "./useAppStore";

const MAX_UNDO_HISTORY = 30;
export type InsertPosition = "afterSelected" | "start" | "end";

function buildInitialPages(doc: PreviewDocMeta, isExternal: boolean): ManagedPageItem[] {
  const items: ManagedPageItem[] = [];
  for (let p = 1; p <= doc.pageCount; p += 1) {
    items.push({
      id: crypto.randomUUID(),
      docId: doc.docId,
      sourcePath: doc.path,
      sourceName: doc.name,
      sourcePage: p,
      rotationDelta: 0,
      isExternal,
    });
  }
  return items;
}

function normalizeRotation(deg: number): RotationAngle {
  const mod = ((deg % 360) + 360) % 360;
  if (mod === 90 || mod === 180 || mod === 270) return mod;
  return 0;
}

function computePagesSignature(pages: ManagedPageItem[]): string {
  return pages
    .map((p) => `${p.docId}:${p.sourcePage}:${p.rotationDelta}`)
    .join("|");
}

let pendingDiscardResolvers: Array<(discard: boolean) => void> = [];

interface PageManageState {
  primaryDoc: PreviewDocMeta | null;
  loadedDocs: Record<string, PreviewDocMeta>;
  openingDoc: boolean;

  pages: ManagedPageItem[];
  savedSignature: string;
  hasUnsavedChanges: boolean;
  discardModalOpen: boolean;
  undoStack: ManagedPageItem[][];
  selectedIndex: number;
  zoomPercent: number;

  pendingInsertDoc: PreviewDocMeta | null;
  openingInsertDoc: boolean;
  insertRangeSpec: string;
  insertPosition: InsertPosition;

  outputDir: string | null;
  outputName: string;
  activeJobId: string | null;
  error: string | null;
  saveResult: PageComposeResultSummary | null;

  openPrimaryPdf: (path: string) => Promise<void>;
  closeDocument: () => Promise<void>;
  selectPage: (index: number) => void;
  setZoomPercent: (zoom: number) => void;

  movePage: (fromIndex: number, toIndex: number) => void;
  rotatePage: (index: number, delta: -90 | 90) => void;
  duplicatePage: (index: number) => void;
  deletePage: (index: number) => void;
  undo: () => void;
  resetAllEdits: () => void;

  prepareInsertPdf: (path: string) => Promise<void>;
  cancelInsertPdf: () => Promise<void>;
  setInsertRangeSpec: (spec: string) => void;
  setInsertPosition: (pos: InsertPosition) => void;
  confirmInsertPages: () => void;

  setOutputDir: (dir: string | null) => void;
  setOutputName: (name: string) => void;
  startSaveNewPdf: () => Promise<void>;
  cancelSaveJob: () => Promise<void>;
  handleSaveFinished: (event: PageComposeFinishedEvent) => void;

  requestDiscardConfirmation: () => Promise<boolean>;
  resolveDiscardConfirmation: (discard: boolean) => void;
}

export const usePageManageStore = create<PageManageState>((set, get) => ({
  primaryDoc: null,
  loadedDocs: {},
  openingDoc: false,

  pages: [],
  savedSignature: "",
  hasUnsavedChanges: false,
  discardModalOpen: false,
  undoStack: [],
  selectedIndex: 0,
  zoomPercent: 100,

  pendingInsertDoc: null,
  openingInsertDoc: false,
  insertRangeSpec: "",
  insertPosition: "afterSelected",

  outputDir: null,
  outputName: "",
  activeJobId: null,
  error: null,
  saveResult: null,

  openPrimaryPdf: async (path) => {
    if (!path.toLowerCase().endsWith(".pdf")) {
      set({ error: "請選取副檔名為 .pdf 的檔案。" });
      return;
    }

    const prevDocIds = Object.keys(get().loadedDocs);
    if (get().pendingInsertDoc) {
      prevDocIds.push(get().pendingInsertDoc!.docId);
    }

    set({ openingDoc: true, error: null, saveResult: null });
    try {
      const meta = await invoke<PreviewDocMeta>("open_preview_pdf", { path });

      const obsoleteIds = prevDocIds.filter((id) => id !== meta.docId);
      if (obsoleteIds.length > 0) {
        await Promise.all(obsoleteIds.map((id) => releasePdfDocument(id)));
        await invoke("release_preview_pdfs", { docIds: obsoleteIds });
      }

      const initialPages = buildInitialPages(meta, false);
      const sig = computePagesSignature(initialPages);

      set({
        primaryDoc: meta,
        loadedDocs: { [meta.docId]: meta },
        openingDoc: false,
        pages: initialPages,
        savedSignature: sig,
        hasUnsavedChanges: false,
        undoStack: [],
        selectedIndex: 0,
        pendingInsertDoc: null,
        insertRangeSpec: "",
        outputName: "",
        error: null,
        saveResult: null,
      });
    } catch (err) {
      set({
        openingDoc: false,
        error: err instanceof Error ? err.message : String(err),
      });
    }
  },

  closeDocument: async () => {
    const state = get();
    const docIds = Object.keys(state.loadedDocs);
    if (state.pendingInsertDoc && !docIds.includes(state.pendingInsertDoc.docId)) {
      docIds.push(state.pendingInsertDoc.docId);
    }

    set({
      primaryDoc: null,
      loadedDocs: {},
      pages: [],
      savedSignature: "",
      hasUnsavedChanges: false,
      undoStack: [],
      selectedIndex: 0,
      pendingInsertDoc: null,
      insertRangeSpec: "",
      outputName: "",
      error: null,
      saveResult: null,
    });

    await releaseAllPdfDocuments();
    if (docIds.length > 0) {
      try {
        await invoke("release_preview_pdfs", { docIds });
      } catch {
        // Ignore cleanup errors.
      }
    }
  },

  selectPage: (index) =>
    set((state) => ({
      selectedIndex: Math.max(0, Math.min(state.pages.length - 1, index)),
    })),

  setZoomPercent: (zoom) =>
    set({ zoomPercent: Math.max(50, Math.min(200, zoom)) }),

  movePage: (fromIndex, toIndex) =>
    set((state) => {
      if (
        fromIndex === toIndex ||
        fromIndex < 0 ||
        toIndex < 0 ||
        fromIndex >= state.pages.length ||
        toIndex >= state.pages.length
      ) {
        return state;
      }
      const next = [...state.pages];
      const [moved] = next.splice(fromIndex, 1);
      next.splice(toIndex, 0, moved);
      return {
        pages: next,
        hasUnsavedChanges: computePagesSignature(next) !== state.savedSignature,
        undoStack: [...state.undoStack, state.pages].slice(-MAX_UNDO_HISTORY),
        selectedIndex: toIndex,
        saveResult: null,
        error: null,
      };
    }),

  rotatePage: (index, delta) =>
    set((state) => {
      if (index < 0 || index >= state.pages.length) return state;
      const next = state.pages.map((item, i) =>
        i === index
          ? { ...item, rotationDelta: normalizeRotation(item.rotationDelta + delta) }
          : item,
      );
      return {
        pages: next,
        hasUnsavedChanges: computePagesSignature(next) !== state.savedSignature,
        undoStack: [...state.undoStack, state.pages].slice(-MAX_UNDO_HISTORY),
        saveResult: null,
        error: null,
      };
    }),

  duplicatePage: (index) =>
    set((state) => {
      if (index < 0 || index >= state.pages.length) return state;
      const target = state.pages[index];
      const copy: ManagedPageItem = {
        ...target,
        id: crypto.randomUUID(),
      };
      const next = [...state.pages];
      next.splice(index + 1, 0, copy);
      return {
        pages: next,
        hasUnsavedChanges: computePagesSignature(next) !== state.savedSignature,
        undoStack: [...state.undoStack, state.pages].slice(-MAX_UNDO_HISTORY),
        selectedIndex: index + 1,
        saveResult: null,
        error: null,
      };
    }),

  deletePage: (index) =>
    set((state) => {
      if (state.pages.length <= 1) {
        return { error: "文件至少需保留 1 頁，無法刪除最後一頁。" };
      }
      if (index < 0 || index >= state.pages.length) return state;
      const next = state.pages.filter((_, i) => i !== index);
      const nextSelected = Math.min(state.selectedIndex, next.length - 1);
      return {
        pages: next,
        hasUnsavedChanges: computePagesSignature(next) !== state.savedSignature,
        undoStack: [...state.undoStack, state.pages].slice(-MAX_UNDO_HISTORY),
        selectedIndex: Math.max(0, nextSelected),
        saveResult: null,
        error: null,
      };
    }),

  undo: () =>
    set((state) => {
      if (state.undoStack.length === 0) return state;
      const previous = state.undoStack[state.undoStack.length - 1];
      return {
        pages: previous,
        hasUnsavedChanges: computePagesSignature(previous) !== state.savedSignature,
        undoStack: state.undoStack.slice(0, -1),
        selectedIndex: Math.min(state.selectedIndex, Math.max(0, previous.length - 1)),
        saveResult: null,
        error: null,
      };
    }),

  resetAllEdits: () =>
    set((state) => {
      if (!state.primaryDoc) return state;
      const fresh = buildInitialPages(state.primaryDoc, false);
      return {
        pages: fresh,
        hasUnsavedChanges: computePagesSignature(fresh) !== state.savedSignature,
        undoStack: [...state.undoStack, state.pages].slice(-MAX_UNDO_HISTORY),
        selectedIndex: 0,
        saveResult: null,
        error: null,
      };
    }),

  prepareInsertPdf: async (path) => {
    if (!path.toLowerCase().endsWith(".pdf")) {
      set({ error: "請選取副檔名為 .pdf 的檔案。" });
      return;
    }

    const prevPending = get().pendingInsertDoc;
    set({ openingInsertDoc: true, error: null });
    try {
      const meta = await invoke<PreviewDocMeta>("open_preview_pdf", { path });
      if (
        prevPending &&
        prevPending.docId !== meta.docId &&
        !get().loadedDocs[prevPending.docId]
      ) {
        await releasePdfDocument(prevPending.docId);
        try {
          await invoke("release_preview_pdfs", { docIds: [prevPending.docId] });
        } catch {
          // Ignore cleanup errors.
        }
      }
      const defaultRange = meta.pageCount === 1 ? "1" : `1-${meta.pageCount}`;
      set({
        openingInsertDoc: false,
        pendingInsertDoc: meta,
        insertRangeSpec: defaultRange,
        insertPosition: "afterSelected",
        error: null,
      });
    } catch (err) {
      set({
        openingInsertDoc: false,
        error: err instanceof Error ? err.message : String(err),
      });
    }
  },

  cancelInsertPdf: async () => {
    const state = get();
    const pending = state.pendingInsertDoc;
    set({ pendingInsertDoc: null, insertRangeSpec: "" });
    if (pending && !state.loadedDocs[pending.docId]) {
      await releasePdfDocument(pending.docId);
      try {
        await invoke("release_preview_pdfs", { docIds: [pending.docId] });
      } catch {
        // Ignore cleanup errors.
      }
    }
  },

  setInsertRangeSpec: (spec) => set({ insertRangeSpec: spec, error: null }),
  setInsertPosition: (pos) => set({ insertPosition: pos }),

  confirmInsertPages: () => {
    const state = get();
    const insertDoc = state.pendingInsertDoc;
    if (!insertDoc) return;

    const parsed = expandPageSpecToNumbers(state.insertRangeSpec, insertDoc.pageCount);
    if (parsed.error || parsed.pages.length === 0) {
      set({ error: parsed.error ?? "請輸入有效的插入頁碼。" });
      return;
    }

    const isExternal = state.primaryDoc?.docId !== insertDoc.docId;
    const newItems: ManagedPageItem[] = parsed.pages.map((p) => ({
      id: crypto.randomUUID(),
      docId: insertDoc.docId,
      sourcePath: insertDoc.path,
      sourceName: insertDoc.name,
      sourcePage: p,
      rotationDelta: 0,
      isExternal,
    }));

    let insertAt = state.pages.length;
    if (state.insertPosition === "start") {
      insertAt = 0;
    } else if (state.insertPosition === "afterSelected") {
      insertAt = Math.min(state.pages.length, state.selectedIndex + 1);
    }

    const nextPages = [...state.pages];
    nextPages.splice(insertAt, 0, ...newItems);

    set({
      loadedDocs: { ...state.loadedDocs, [insertDoc.docId]: insertDoc },
      pages: nextPages,
      hasUnsavedChanges: computePagesSignature(nextPages) !== state.savedSignature,
      undoStack: [...state.undoStack, state.pages].slice(-MAX_UNDO_HISTORY),
      selectedIndex: insertAt,
      pendingInsertDoc: null,
      insertRangeSpec: "",
      saveResult: null,
      error: null,
    });
  },

  setOutputDir: (dir) => set({ outputDir: dir, error: null }),
  setOutputName: (name) => set({ outputName: name, error: null }),

  startSaveNewPdf: async () => {
    const state = get();
    if (state.activeJobId || !state.primaryDoc) return;
    if (state.pages.length === 0) {
      set({ error: "輸出文件至少需要保留 1 頁。" });
      return;
    }

    const jobId = crypto.randomUUID();
    const effectiveOutputDir =
      state.outputDir ?? useAppStore.getState().defaultOutputDir;

    set({ activeJobId: jobId, error: null, saveResult: null });
    try {
      await invoke<string>("start_page_compose_job", {
        request: {
          jobId,
          primarySourcePath: state.primaryDoc.path,
          pages: state.pages.map((p) => ({
            sourcePath: p.sourcePath,
            sourcePage: p.sourcePage,
            rotationDelta: p.rotationDelta,
          })),
          outputDir: effectiveOutputDir,
          outputName: state.outputName.trim() || null,
        },
      });
    } catch (err) {
      set({
        activeJobId: null,
        error: err instanceof Error ? err.message : String(err),
      });
    }
  },

  cancelSaveJob: async () => {
    const jobId = get().activeJobId;
    if (!jobId) return;
    try {
      await invoke<boolean>("cancel_task", { taskId: jobId });
    } catch (err) {
      set({ error: err instanceof Error ? err.message : String(err) });
    }
  },

  handleSaveFinished: (event) => {
    const state = get();
    if (state.activeJobId !== event.jobId) return;

    if (
      event.status === "success" &&
      event.outputPath &&
      event.pageCount !== null &&
      event.sizeBytes !== null
    ) {
      const fileName = event.outputPath.split(/[\\/]/).pop() ?? "edited.pdf";
      useAppStore.getState().recordRecentTask({
        id: event.jobId,
        timestamp: new Date().toISOString(),
        tool: "pages",
        fileName,
        outputBytes: event.sizeBytes,
        detail: `頁面管理 · 共 ${event.pageCount} 頁`,
        outputPath: event.outputPath,
      });

      const newSavedSig = computePagesSignature(state.pages);
      set({
        activeJobId: null,
        savedSignature: newSavedSig,
        hasUnsavedChanges: false,
        saveResult: {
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
        activeJobId: null,
        error: "已取消儲存任務。",
      });
      return;
    }

    set({
      activeJobId: null,
      error: event.error ?? "儲存新 PDF 失敗。",
    });
  },

  requestDiscardConfirmation: () => {
    const state = get();
    if (!state.hasUnsavedChanges) {
      return Promise.resolve(true);
    }
    set({ discardModalOpen: true });
    return new Promise<boolean>((resolve) => {
      pendingDiscardResolvers.push(resolve);
    });
  },

  resolveDiscardConfirmation: (discard) => {
    const resolvers = pendingDiscardResolvers;
    pendingDiscardResolvers = [];
    set({ discardModalOpen: false });
    for (const resolve of resolvers) {
      resolve(discard);
    }
  },
}));
