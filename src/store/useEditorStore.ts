import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { acquirePdfDocument, releaseAllPdfDocuments, releasePdfDocument } from "../utils/pdfDocCache";
import { expandPageSpecToNumbers } from "../utils/pageRange";
import type { ManagedPageItem, PreviewDocMeta, RotationAngle } from "../types";

export type EditorTool =
  | "select"
  | "text"
  | "image"
  | "rect"
  | "line"
  | "ellipse"
  | "annotation";

export type InsertPosition = "afterSelected" | "start" | "end";

export interface FontInfo {
  id: string;
  family: string;
  familyEn?: string | null;
  postscriptName: string;
  path: string;
  source: "system" | "imported";
  format: string;
  embeddingAllowed: boolean;
  embeddingNote: string | null;
  supportsCjk: boolean;
}

export interface EditorDocumentInfo {
  path: string;
  name: string;
  pageCount: number;
  encrypted: boolean;
  hasDigitalSignature: boolean;
  warnings: string[];
}

export interface EditorTextRun {
  id: string;
  pageNumber: number;
  opIndex: number;
  opIndices: number[];
  text: string;
  x: number;
  y: number;
  width: number;
  height: number;
  fontResourceName: string;
  fontName: string;
  fontSize: number;
  matrixScale: number;
  lineHeight?: number;
  color: string;
  isSubsetFont: boolean;
  isEmbedded: boolean;
  editable: boolean;
  editabilityNote: string | null;
}

export interface EditorImageObject {
  id: string;
  pageNumber: number;
  opIndex: number;
  xobjectName: string;
  x: number;
  y: number;
  width: number;
  height: number;
  pixelWidth: number;
  pixelHeight: number;
}

export interface EditorPageObjects {
  pageNumber: number;
  width: number;
  height: number;
  rotation: number;
  textRuns: EditorTextRun[];
  images: EditorImageObject[];
  isScannedPage: boolean;
}

export interface NativeTextEdit {
  pageId: string;
  runId: string;
  opIndex: number;
  opIndices: number[];
  x: number;
  y: number;
  newText: string;
  fontPath: string | null;
  fontSize: number;
  matrixScale: number;
  lineHeight?: number;
  color: string;
  deleted: boolean;
}

export interface NativeImageEdit {
  pageId: string;
  imageId: string;
  opIndex: number;
  x: number;
  y: number;
  width: number;
  height: number;
  deleted: boolean;
}

export interface AddedTextBox {
  id: string;
  pageId: string;
  x: number;
  y: number;
  width: number;
  height: number;
  text: string;
  fontPath: string | null;
  fontSize: number;
  color: string;
  align: "left" | "center" | "right";
  rotation: number;
}

export interface AddedImageObject {
  id: string;
  pageId: string;
  sourcePath: string;
  previewName: string;
  previewDataUrl: string;
  x: number;
  y: number;
  width: number;
  height: number;
  rotation: number;
  cropTop: number;
  cropRight: number;
  cropBottom: number;
  cropLeft: number;
}

export interface AddedShapeObject {
  id: string;
  pageId: string;
  kind: "rect" | "line" | "ellipse";
  x: number;
  y: number;
  width: number;
  height: number;
  strokeColor: string;
  fillColor: string | null;
  strokeWidth: number;
  rotation: number;
}

export interface AddedAnnotationObject {
  id: string;
  pageId: string;
  kind: "note" | "highlight" | "freetext";
  x: number;
  y: number;
  width: number;
  height: number;
  contents: string;
  color: string;
  author: string;
  rotation: number;
}

export type SelectedItem =
  | { kind: "nativeText"; id: string; pageId: string; opIndex: number }
  | { kind: "nativeImage"; id: string; pageId: string; opIndex: number }
  | { kind: "addedText"; id: string }
  | { kind: "addedImage"; id: string }
  | { kind: "addedShape"; id: string }
  | { kind: "addedAnnotation"; id: string };

export type EditorPageEntry = ManagedPageItem;

interface EditSnapshot {
  pages: EditorPageEntry[];
  textEdits: Record<string, NativeTextEdit>;
  imageEdits: Record<string, NativeImageEdit>;
  addedTexts: AddedTextBox[];
  addedImages: AddedImageObject[];
  addedShapes: AddedShapeObject[];
  addedAnnotations: AddedAnnotationObject[];
}

type ClipboardItem =
  | { kind: "addedText"; data: AddedTextBox }
  | { kind: "addedImage"; data: AddedImageObject }
  | { kind: "addedShape"; data: AddedShapeObject }
  | { kind: "addedAnnotation"; data: AddedAnnotationObject };

interface EditorSaveResult {
  outputPath: string;
  pageCount: number;
  outputBytes: number;
  warnings: string[];
}

function emptySnapshot(): EditSnapshot {
  return {
    pages: [],
    textEdits: {},
    imageEdits: {},
    addedTexts: [],
    addedImages: [],
    addedShapes: [],
    addedAnnotations: [],
  };
}

function cloneSnapshot(s: EditSnapshot): EditSnapshot {
  return {
    pages: structuredClone(s.pages),
    textEdits: structuredClone(s.textEdits),
    imageEdits: structuredClone(s.imageEdits),
    addedTexts: structuredClone(s.addedTexts),
    addedImages: structuredClone(s.addedImages),
    addedShapes: structuredClone(s.addedShapes),
    addedAnnotations: structuredClone(s.addedAnnotations),
  };
}

function computePagesSignature(pages: EditorPageEntry[]): string {
  return pages.map((p) => `${p.docId}:${p.sourcePage}:${p.rotationDelta}`).join("|");
}

function isSnapshotDirty(s: EditSnapshot, savedPagesSignature: string): boolean {
  if (savedPagesSignature && computePagesSignature(s.pages) !== savedPagesSignature) {
    return true;
  }
  return (
    Object.keys(s.textEdits).length > 0 ||
    Object.keys(s.imageEdits).length > 0 ||
    s.addedTexts.length > 0 ||
    s.addedImages.length > 0 ||
    s.addedShapes.length > 0 ||
    s.addedAnnotations.length > 0
  );
}

function buildInitialPages(doc: PreviewDocMeta, isExternal: boolean): EditorPageEntry[] {
  const items: EditorPageEntry[] = [];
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

export function nativeEditKey(pageId: string, objectId: string): string {
  return `${pageId}::${objectId}`;
}

function pageCacheKey(docId: string, sourcePage: number): string {
  return `${docId}:${sourcePage}`;
}

let discardResolver: ((discard: boolean) => void) | null = null;
let idCounter = 1;
function nextId(prefix: string): string {
  idCounter += 1;
  return `${prefix}-${Date.now()}-${idCounter}`;
}

interface EditorState {
  docInfo: EditorDocumentInfo | null;
  previewHandle: PreviewDocMeta | null;
  loadedDocs: Record<string, PreviewDocMeta>;
  savedPagesSignature: string;
  currentPageId: string | null;
  currentPage: number; // 1-based index into edits.pages
  zoom: number;
  activeTool: EditorTool;
  loadingDoc: boolean;
  loadingPage: boolean;
  saving: boolean;
  error: string | null;
  statusMessage: string | null;
  lastSavedPath: string | null;

  // Per-source-page inspected objects cache keyed by `${docId}:${sourcePage}`
  pageObjects: Record<string, EditorPageObjects>;

  // Pending external PDF insert dialog state
  pendingInsertDoc: PreviewDocMeta | null;
  openingInsertDoc: boolean;
  insertRangeSpec: string;
  insertPosition: InsertPosition;

  // Fonts
  fonts: FontInfo[];
  fontsLoaded: boolean;
  defaultFontPath: string | null;

  // Current edits & undo/redo stacks (pages + content unified)
  edits: EditSnapshot;
  undoStack: EditSnapshot[];
  redoStack: EditSnapshot[];
  hasUnsavedChanges: boolean;

  // Selection & clipboard
  selected: SelectedItem | null;
  clipboard: ClipboardItem | null;

  // Unsaved confirmation modal
  discardModalOpen: boolean;

  // Actions
  loadFonts: () => Promise<void>;
  importFontDialog: () => Promise<void>;
  openPdfDialog: () => Promise<void>;
  openPdfPath: (path: string) => Promise<void>;
  closeDocument: () => Promise<void>;
  setCurrentPage: (pageIndex1Based: number) => Promise<void>;
  selectPageById: (pageId: string) => Promise<void>;
  setZoom: (zoom: number) => void;
  setActiveTool: (tool: EditorTool) => void;
  setSelected: (sel: SelectedItem | null) => void;
  setError: (err: string | null) => void;

  // Integrated page management actions
  movePage: (fromIndex: number, toIndex: number) => void;
  rotatePage: (index: number, delta: -90 | 90) => void;
  duplicatePage: (index: number) => void;
  deletePage: (index: number) => void;
  prepareInsertPdfDialog: () => Promise<void>;
  prepareInsertPdf: (path: string) => Promise<void>;
  cancelInsertPdf: () => Promise<void>;
  setInsertRangeSpec: (spec: string) => void;
  setInsertPosition: (pos: InsertPosition) => void;
  confirmInsertPages: () => Promise<void>;

  // Editing mutations (all recorded in undo stack)
  updateNativeText: (pageId: string, run: EditorTextRun, patch: Partial<NativeTextEdit>) => void;
  deleteNativeText: (pageId: string, run: EditorTextRun) => void;
  updateNativeImage: (pageId: string, img: EditorImageObject, patch: Partial<NativeImageEdit>) => void;
  deleteNativeImage: (pageId: string, img: EditorImageObject) => void;

  addTextBox: (pageId: string, x: number, y: number) => void;
  updateAddedText: (id: string, patch: Partial<AddedTextBox>) => void;
  addImageDialogCentered: () => Promise<void>;
  addImageFromPath: (
    path: string,
    targetPageId?: string,
    offsetPx?: number,
    explicitPos?: { x: number; y: number },
  ) => Promise<void>;
  updateAddedImage: (id: string, patch: Partial<AddedImageObject>) => void;
  addShape: (
    pageId: string,
    kind: "rect" | "line" | "ellipse",
    x: number,
    y: number,
    width: number,
    height: number,
  ) => void;
  updateAddedShape: (id: string, patch: Partial<AddedShapeObject>) => void;
  addAnnotation: (pageId: string, x: number, y: number) => void;
  updateAddedAnnotation: (id: string, patch: Partial<AddedAnnotationObject>) => void;

  deleteSelected: () => void;
  copySelected: () => void;
  pasteClipboard: () => void;
  undo: () => void;
  redo: () => void;
  saveAsDialog: () => Promise<void>;

  requestDiscardConfirmation: () => Promise<boolean>;
  resolveDiscardConfirmation: (discard: boolean) => void;
}

export const useEditorStore = create<EditorState>((set, get) => {
  function commitEdit(mutator: (draft: EditSnapshot) => void) {
    const current = get().edits;
    const prevSnapshot = cloneSnapshot(current);
    const nextSnapshot = cloneSnapshot(current);
    mutator(nextSnapshot);

    const nextUndo = [...get().undoStack, prevSnapshot].slice(-50);
    set({
      edits: nextSnapshot,
      undoStack: nextUndo,
      redoStack: [],
      hasUnsavedChanges: isSnapshotDirty(nextSnapshot, get().savedPagesSignature),
      statusMessage: null,
    });
  }

  async function ensurePageObjectsLoaded(entry: EditorPageEntry) {
    const key = pageCacheKey(entry.docId, entry.sourcePage);
    if (get().pageObjects[key]) return;

    set({ loadingPage: true });
    try {
      const objs = await invoke<EditorPageObjects>("editor_inspect_page", {
        path: entry.sourcePath,
        pageNumber: entry.sourcePage,
      });
      set((s) => ({
        pageObjects: { ...s.pageObjects, [key]: objs },
        loadingPage: false,
      }));
    } catch (err) {
      set({
        loadingPage: false,
        error: `無法解析來源第 ${entry.sourcePage} 頁物件：${String(err)}`,
      });
    }
  }

  return {
    docInfo: null,
    previewHandle: null,
    loadedDocs: {},
    savedPagesSignature: "",
    currentPageId: null,
    currentPage: 1,
    zoom: 1.0,
    activeTool: "select",
    loadingDoc: false,
    loadingPage: false,
    saving: false,
    error: null,
    statusMessage: null,
    lastSavedPath: null,
    pageObjects: {},
    pendingInsertDoc: null,
    openingInsertDoc: false,
    insertRangeSpec: "",
    insertPosition: "afterSelected",
    fonts: [],
    fontsLoaded: false,
    defaultFontPath: null,
    edits: emptySnapshot(),
    undoStack: [],
    redoStack: [],
    hasUnsavedChanges: false,
    selected: null,
    clipboard: null,
    discardModalOpen: false,

    loadFonts: async () => {
      if (get().fontsLoaded) return;
      try {
        const fonts = await invoke<FontInfo[]>("editor_list_fonts");
        const preferred =
          fonts.find((f) => f.embeddingAllowed && f.supportsCjk) ??
          fonts.find((f) => f.embeddingAllowed) ??
          null;
        set({
          fonts,
          fontsLoaded: true,
          defaultFontPath: preferred ? preferred.path : null,
        });
      } catch (err) {
        set({ error: `無法載入系統字型清單：${String(err)}` });
      }
    },

    importFontDialog: async () => {
      const selected = await open({
        multiple: false,
        title: "匯入字型 (.ttf / .otf)",
        filters: [{ name: "字型檔案", extensions: ["ttf", "otf", "ttc"] }],
      });
      if (!selected || typeof selected !== "string") return;
      try {
        const imported = await invoke<FontInfo>("editor_import_font", { path: selected });
        const existing = get().fonts.filter((f) => f.id !== imported.id);
        set({
          fonts: [imported, ...existing],
          defaultFontPath: imported.path,
          statusMessage: `已匯入字型「${imported.family}」（僅供本程式使用，未安裝至系統）。`,
          error: null,
        });
      } catch (err) {
        set({ error: String(err) });
      }
    },

    openPdfDialog: async () => {
      const selected = await open({
        multiple: false,
        title: "開啟 PDF 檔案進行編輯",
        filters: [{ name: "PDF 文件", extensions: ["pdf"] }],
      });
      if (!selected || typeof selected !== "string") return;
      await get().openPdfPath(selected);
    },

    openPdfPath: async (path: string) => {
      if (get().hasUnsavedChanges) {
        const discard = await get().requestDiscardConfirmation();
        if (!discard) return;
      }

      const prevDocIds = Object.keys(get().loadedDocs);
      const pending = get().pendingInsertDoc;
      if (pending && !prevDocIds.includes(pending.docId)) {
        prevDocIds.push(pending.docId);
      }
      if (prevDocIds.length > 0) {
        await releaseAllPdfDocuments();
        void invoke("release_preview_pdfs", { docIds: prevDocIds }).catch(() => {});
      }

      set({
        loadingDoc: true,
        error: null,
        statusMessage: null,
        selected: null,
        pageObjects: {},
        pendingInsertDoc: null,
        insertRangeSpec: "",
        edits: emptySnapshot(),
        undoStack: [],
        redoStack: [],
        hasUnsavedChanges: false,
        lastSavedPath: null,
      });

      void get().loadFonts();

      try {
        const info = await invoke<EditorDocumentInfo>("editor_inspect_document", { path });
        if (info.encrypted) {
          set({
            docInfo: info,
            previewHandle: null,
            loadedDocs: {},
            currentPageId: null,
            loadingDoc: false,
            error: info.warnings[0] ?? "此 PDF 受密碼保護，無法直接編輯。",
          });
          return;
        }

        const handle = await invoke<PreviewDocMeta>("open_preview_pdf", { path });
        const initialPages = buildInitialPages(handle, false);
        const sig = computePagesSignature(initialPages);
        const firstPageId = initialPages[0]?.id ?? null;

        set({
          docInfo: info,
          previewHandle: handle,
          loadedDocs: { [handle.docId]: handle },
          savedPagesSignature: sig,
          edits: { ...emptySnapshot(), pages: initialPages },
          currentPageId: firstPageId,
          currentPage: 1,
          zoom: 1.0,
          activeTool: "select",
          loadingDoc: false,
        });

        if (initialPages[0]) {
          await ensurePageObjectsLoaded(initialPages[0]);
        }
      } catch (err) {
        set({
          docInfo: null,
          previewHandle: null,
          loadedDocs: {},
          currentPageId: null,
          loadingDoc: false,
          error: String(err),
        });
      }
    },

    closeDocument: async () => {
      if (get().hasUnsavedChanges) {
        const discard = await get().requestDiscardConfirmation();
        if (!discard) return;
      }
      const prevDocIds = Object.keys(get().loadedDocs);
      const pending = get().pendingInsertDoc;
      if (pending && !prevDocIds.includes(pending.docId)) {
        prevDocIds.push(pending.docId);
      }
      set({
        docInfo: null,
        previewHandle: null,
        loadedDocs: {},
        savedPagesSignature: "",
        currentPageId: null,
        currentPage: 1,
        pageObjects: {},
        pendingInsertDoc: null,
        insertRangeSpec: "",
        edits: emptySnapshot(),
        undoStack: [],
        redoStack: [],
        hasUnsavedChanges: false,
        selected: null,
        error: null,
        statusMessage: null,
        lastSavedPath: null,
      });
      await releaseAllPdfDocuments();
      if (prevDocIds.length > 0) {
        void invoke("release_preview_pdfs", { docIds: prevDocIds }).catch(() => {});
      }
    },

    setCurrentPage: async (pageIndex1Based: number) => {
      const pages = get().edits.pages;
      if (pages.length === 0) return;
      const idx = Math.max(0, Math.min(pages.length - 1, pageIndex1Based - 1));
      const entry = pages[idx];
      set({ currentPage: idx + 1, currentPageId: entry.id, selected: null });
      await ensurePageObjectsLoaded(entry);
    },

    selectPageById: async (pageId: string) => {
      const pages = get().edits.pages;
      const idx = pages.findIndex((p) => p.id === pageId);
      if (idx === -1) return;
      const entry = pages[idx];
      set({ currentPage: idx + 1, currentPageId: entry.id, selected: null });
      await ensurePageObjectsLoaded(entry);
    },

    setZoom: (zoom: number) => {
      set({ zoom: Math.max(0.35, Math.min(3.0, Math.round(zoom * 100) / 100)) });
    },

    setActiveTool: (tool: EditorTool) => {
      set({ activeTool: tool });
    },

    setSelected: (sel: SelectedItem | null) => {
      set({ selected: sel });
    },

    setError: (err: string | null) => set({ error: err }),

    movePage: (fromIndex, toIndex) => {
      const pages = get().edits.pages;
      if (
        fromIndex === toIndex ||
        fromIndex < 0 ||
        toIndex < 0 ||
        fromIndex >= pages.length ||
        toIndex >= pages.length
      ) {
        return;
      }
      const activeId = get().currentPageId;
      commitEdit((draft) => {
        const [moved] = draft.pages.splice(fromIndex, 1);
        draft.pages.splice(toIndex, 0, moved);
      });
      const nextPages = get().edits.pages;
      const nextIdx = activeId ? nextPages.findIndex((p) => p.id === activeId) : toIndex;
      set({
        currentPage: (nextIdx >= 0 ? nextIdx : toIndex) + 1,
        currentPageId: nextPages[nextIdx >= 0 ? nextIdx : toIndex]?.id ?? null,
        error: null,
      });
    },

    rotatePage: (index, delta) => {
      const pages = get().edits.pages;
      if (index < 0 || index >= pages.length) return;
      commitEdit((draft) => {
        const target = draft.pages[index];
        if (target) {
          target.rotationDelta = normalizeRotation(target.rotationDelta + delta);
        }
      });
      set({ error: null });
    },

    duplicatePage: (index) => {
      const pages = get().edits.pages;
      if (index < 0 || index >= pages.length) return;
      const source = pages[index];
      const newPageId = crypto.randomUUID();
      commitEdit((draft) => {
        const copyEntry: EditorPageEntry = {
          ...source,
          id: newPageId,
        };
        draft.pages.splice(index + 1, 0, copyEntry);

        // Deep-clone any edits and added objects attached to the duplicated page.
        for (const te of Object.values(draft.textEdits)) {
          if (te.pageId === source.id) {
            const newKey = nativeEditKey(newPageId, te.runId);
            draft.textEdits[newKey] = { ...structuredClone(te), pageId: newPageId };
          }
        }
        for (const ie of Object.values(draft.imageEdits)) {
          if (ie.pageId === source.id) {
            const newKey = nativeEditKey(newPageId, ie.imageId);
            draft.imageEdits[newKey] = { ...structuredClone(ie), pageId: newPageId };
          }
        }
        const clonedTexts = draft.addedTexts
          .filter((t) => t.pageId === source.id)
          .map((t) => ({ ...structuredClone(t), id: nextId("txt"), pageId: newPageId }));
        const clonedImgs = draft.addedImages
          .filter((i) => i.pageId === source.id)
          .map((i) => ({ ...structuredClone(i), id: nextId("img"), pageId: newPageId }));
        const clonedShapes = draft.addedShapes
          .filter((s) => s.pageId === source.id)
          .map((s) => ({ ...structuredClone(s), id: nextId("shp"), pageId: newPageId }));
        const clonedAnnots = draft.addedAnnotations
          .filter((a) => a.pageId === source.id)
          .map((a) => ({ ...structuredClone(a), id: nextId("ann"), pageId: newPageId }));

        draft.addedTexts.push(...clonedTexts);
        draft.addedImages.push(...clonedImgs);
        draft.addedShapes.push(...clonedShapes);
        draft.addedAnnotations.push(...clonedAnnots);
      });
      set({
        currentPage: index + 2,
        currentPageId: newPageId,
        selected: null,
        error: null,
      });
    },

    deletePage: (index) => {
      const pages = get().edits.pages;
      if (pages.length <= 1) {
        set({ error: "文件至少需保留 1 頁，無法刪除最後一頁。" });
        return;
      }
      if (index < 0 || index >= pages.length) return;
      const removedId = pages[index].id;
      commitEdit((draft) => {
        draft.pages.splice(index, 1);
        for (const [k, te] of Object.entries(draft.textEdits)) {
          if (te.pageId === removedId) delete draft.textEdits[k];
        }
        for (const [k, ie] of Object.entries(draft.imageEdits)) {
          if (ie.pageId === removedId) delete draft.imageEdits[k];
        }
        draft.addedTexts = draft.addedTexts.filter((t) => t.pageId !== removedId);
        draft.addedImages = draft.addedImages.filter((i) => i.pageId !== removedId);
        draft.addedShapes = draft.addedShapes.filter((s) => s.pageId !== removedId);
        draft.addedAnnotations = draft.addedAnnotations.filter((a) => a.pageId !== removedId);
      });
      const nextPages = get().edits.pages;
      const nextIdx = Math.min(index, nextPages.length - 1);
      const nextEntry = nextPages[nextIdx];
      set({
        currentPage: nextIdx + 1,
        currentPageId: nextEntry?.id ?? null,
        selected: null,
        error: null,
      });
      if (nextEntry) {
        void ensurePageObjectsLoaded(nextEntry);
      }
    },

    prepareInsertPdfDialog: async () => {
      const selected = await open({
        multiple: false,
        title: "選擇要插入的 PDF 檔案",
        filters: [{ name: "PDF 文件", extensions: ["pdf"] }],
      });
      if (typeof selected === "string") {
        await get().prepareInsertPdf(selected);
      }
    },

    prepareInsertPdf: async (path: string) => {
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
          void invoke("release_preview_pdfs", { docIds: [prevPending.docId] }).catch(() => {});
        }
        set({
          openingInsertDoc: false,
          pendingInsertDoc: meta,
          insertRangeSpec: meta.pageCount === 1 ? "1" : `1-${meta.pageCount}`,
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
      const pending = get().pendingInsertDoc;
      set({ pendingInsertDoc: null, insertRangeSpec: "" });
      if (pending && !get().loadedDocs[pending.docId]) {
        await releasePdfDocument(pending.docId);
        void invoke("release_preview_pdfs", { docIds: [pending.docId] }).catch(() => {});
      }
    },

    setInsertRangeSpec: (spec) => set({ insertRangeSpec: spec, error: null }),
    setInsertPosition: (pos) => set({ insertPosition: pos }),

    confirmInsertPages: async () => {
      const insertDoc = get().pendingInsertDoc;
      if (!insertDoc) return;
      const parsed = expandPageSpecToNumbers(get().insertRangeSpec, insertDoc.pageCount);
      if (parsed.error || parsed.pages.length === 0) {
        set({ error: parsed.error ?? "請輸入有效的插入頁碼。" });
        return;
      }

      const isExternal = get().previewHandle?.docId !== insertDoc.docId;
      const newItems: EditorPageEntry[] = parsed.pages.map((p) => ({
        id: crypto.randomUUID(),
        docId: insertDoc.docId,
        sourcePath: insertDoc.path,
        sourceName: insertDoc.name,
        sourcePage: p,
        rotationDelta: 0,
        isExternal,
      }));

      const curIdx = get().currentPage - 1;
      const curLen = get().edits.pages.length;
      const insertAt =
        get().insertPosition === "start"
          ? 0
          : get().insertPosition === "afterSelected"
            ? Math.min(curLen, curIdx + 1)
            : curLen;

      set((s) => ({
        loadedDocs: { ...s.loadedDocs, [insertDoc.docId]: insertDoc },
        pendingInsertDoc: null,
        insertRangeSpec: "",
        error: null,
      }));

      commitEdit((draft) => {
        draft.pages.splice(insertAt, 0, ...newItems);
      });

      const target = newItems[0];
      if (target) {
        set({ currentPage: insertAt + 1, currentPageId: target.id, selected: null });
        await ensurePageObjectsLoaded(target);
      }
    },

    updateNativeText: (pageId, run, patch) => {
      const key = nativeEditKey(pageId, run.id);
      commitEdit((draft) => {
        const prev = draft.textEdits[key] ?? {
          pageId,
          runId: run.id,
          opIndex: run.opIndex,
          opIndices: run.opIndices,
          x: run.x,
          y: run.y,
          newText: run.text,
          fontPath: null,
          fontSize: run.fontSize,
          matrixScale: run.matrixScale ?? 1.0,
          lineHeight: run.lineHeight ?? run.fontSize * 1.25,
          color: run.color,
          deleted: false,
        };
        const merged: NativeTextEdit = { ...prev, ...patch };
        if (!merged.fontPath && /[^\x00-\x7F]/.test(merged.newText)) {
          merged.fontPath = get().defaultFontPath;
        }
        draft.textEdits[key] = merged;
      });
    },

    deleteNativeText: (pageId, run) => {
      const key = nativeEditKey(pageId, run.id);
      commitEdit((draft) => {
        draft.textEdits[key] = {
          pageId,
          runId: run.id,
          opIndex: run.opIndex,
          opIndices: run.opIndices,
          x: run.x,
          y: run.y,
          newText: "",
          fontPath: null,
          fontSize: run.fontSize,
          matrixScale: run.matrixScale ?? 1.0,
          lineHeight: run.lineHeight ?? run.fontSize * 1.25,
          color: run.color,
          deleted: true,
        };
      });
      set({ selected: null });
    },

    updateNativeImage: (pageId, img, patch) => {
      const key = nativeEditKey(pageId, img.id);
      commitEdit((draft) => {
        const prev = draft.imageEdits[key] ?? {
          pageId,
          imageId: img.id,
          opIndex: img.opIndex,
          x: img.x,
          y: img.y,
          width: img.width,
          height: img.height,
          deleted: false,
        };
        draft.imageEdits[key] = { ...prev, ...patch };
      });
    },

    deleteNativeImage: (pageId, img) => {
      const key = nativeEditKey(pageId, img.id);
      commitEdit((draft) => {
        draft.imageEdits[key] = {
          pageId,
          imageId: img.id,
          opIndex: img.opIndex,
          x: img.x,
          y: img.y,
          width: img.width,
          height: img.height,
          deleted: true,
        };
      });
      set({ selected: null });
    },

    addTextBox: (pageId, x, y) => {
      const id = nextId("txt");
      const item: AddedTextBox = {
        id,
        pageId,
        x,
        y,
        width: 180,
        height: 36,
        text: "新文字方塊",
        fontPath: get().defaultFontPath,
        fontSize: 14,
        color: "#111111",
        align: "left",
        rotation: 0,
      };
      commitEdit((draft) => {
        draft.addedTexts.push(item);
      });
      set({ selected: { kind: "addedText", id }, activeTool: "select" });
    },

    updateAddedText: (id, patch) => {
      commitEdit((draft) => {
        const target = draft.addedTexts.find((t) => t.id === id);
        if (target) Object.assign(target, patch);
      });
    },

    addImageDialogCentered: async () => {
      const pageId = get().currentPageId;
      if (!pageId) return;
      const selected = await open({
        multiple: false,
        title: "選擇要插入的圖片 (PNG / JPG)",
        filters: [{ name: "圖片檔案", extensions: ["png", "jpg", "jpeg"] }],
      });
      if (!selected || typeof selected !== "string") return;
      await get().addImageFromPath(selected, pageId);
    },

    addImageFromPath: async (path, targetPageId, offsetPx = 0, explicitPos) => {
      const pageId = targetPageId ?? get().currentPageId;
      if (!pageId) return;
      const entry = get().edits.pages.find((p) => p.id === pageId);
      if (!entry) return;

      const parts = path.split(/[\\/]/);
      const previewName = parts[parts.length - 1] ?? "image";
      try {
        const preview = await invoke<{ dataUrl: string; width: number; height: number }>(
          "editor_read_image_preview",
          { path },
        );
        // Determine effective visible page dimensions (accounting for rotation).
        let pdfW = 595.28;
        let pdfH = 841.89;
        const cached = get().pageObjects[pageCacheKey(entry.docId, entry.sourcePage)];
        if (cached) {
          const effRot = (cached.rotation + entry.rotationDelta) % 360;
          pdfW = effRot === 90 || effRot === 270 ? cached.height : cached.width;
          pdfH = effRot === 90 || effRot === 270 ? cached.width : cached.height;
        } else {
          const docMeta = get().loadedDocs[entry.docId];
          if (docMeta) {
            try {
              const pdfDoc = await acquirePdfDocument(entry.docId, docMeta.sizeBytes);
              const page = await pdfDoc.getPage(entry.sourcePage);
              const vp = page.getViewport({
                scale: 1,
                rotation: (page.rotate + entry.rotationDelta) % 360,
              });
              pdfW = vp.width;
              pdfH = vp.height;
            } catch {
              // fall back to A4 dimensions
            }
          }
        }

        const maxDim = Math.min(240, Math.min(pdfW, pdfH) * 0.45);
        const aspect =
          preview.width > 0 && preview.height > 0 ? preview.width / preview.height : 4 / 3;
        const width = aspect >= 1 ? Math.round(maxDim) : Math.round(maxDim * aspect);
        const height = aspect >= 1 ? Math.round(maxDim / aspect) : Math.round(maxDim);

        const defaultX = Math.max(0, Math.round(((pdfW - width) / 2 + offsetPx) * 10) / 10);
        const defaultY = Math.max(0, Math.round(((pdfH - height) / 2 - offsetPx) * 10) / 10);
        const x = explicitPos
          ? Math.max(0, Math.min(pdfW - width, Math.round(explicitPos.x * 10) / 10))
          : Math.min(pdfW - width, defaultX);
        const y = explicitPos
          ? Math.max(0, Math.min(pdfH - height, Math.round(explicitPos.y * 10) / 10))
          : Math.min(pdfH - height, defaultY);

        const id = nextId("img");
        const item: AddedImageObject = {
          id,
          pageId,
          sourcePath: path,
          previewName,
          previewDataUrl: preview.dataUrl,
          x,
          y,
          width,
          height,
          rotation: 0,
          cropTop: 0,
          cropRight: 0,
          cropBottom: 0,
          cropLeft: 0,
        };
        commitEdit((draft) => {
          draft.addedImages.push(item);
        });
        set({ selected: { kind: "addedImage", id }, activeTool: "select", error: null });
      } catch (err) {
        set({ error: `無法載入圖片預覽：${String(err)}` });
      }
    },

    updateAddedImage: (id, patch) => {
      commitEdit((draft) => {
        const target = draft.addedImages.find((i) => i.id === id);
        if (target) Object.assign(target, patch);
      });
    },

    addShape: (pageId, kind, x, y, width, height) => {
      const id = nextId("shp");
      const item: AddedShapeObject = {
        id,
        pageId,
        kind,
        x,
        y,
        width: kind === "line" ? width : Math.max(8, width),
        height: kind === "line" ? height : Math.max(8, height),
        strokeColor: "#1D4ED8",
        fillColor: null,
        strokeWidth: 1.5,
        rotation: 0,
      };
      commitEdit((draft) => {
        draft.addedShapes.push(item);
      });
      set({ selected: { kind: "addedShape", id }, activeTool: "select" });
    },

    updateAddedShape: (id, patch) => {
      commitEdit((draft) => {
        const target = draft.addedShapes.find((s) => s.id === id);
        if (target) Object.assign(target, patch);
      });
    },

    addAnnotation: (pageId, x, y) => {
      const id = nextId("ann");
      const item: AddedAnnotationObject = {
        id,
        pageId,
        kind: "note",
        x,
        y: Math.max(0, y - 36),
        width: 120,
        height: 36,
        contents: "新增註解內容",
        color: "#F59E0B",
        author: "PDF Toolbox",
        rotation: 0,
      };
      commitEdit((draft) => {
        draft.addedAnnotations.push(item);
      });
      set({ selected: { kind: "addedAnnotation", id }, activeTool: "select" });
    },

    updateAddedAnnotation: (id, patch) => {
      commitEdit((draft) => {
        const target = draft.addedAnnotations.find((a) => a.id === id);
        if (target) Object.assign(target, patch);
      });
    },

    deleteSelected: () => {
      const sel = get().selected;
      if (!sel) return;
      if (sel.kind === "nativeText") {
        const entry = get().edits.pages.find((p) => p.id === sel.pageId);
        const pageObj = entry ? get().pageObjects[pageCacheKey(entry.docId, entry.sourcePage)] : undefined;
        const run = pageObj?.textRuns.find((r) => r.id === sel.id);
        if (run) get().deleteNativeText(sel.pageId, run);
        return;
      }
      if (sel.kind === "nativeImage") {
        const entry = get().edits.pages.find((p) => p.id === sel.pageId);
        const pageObj = entry ? get().pageObjects[pageCacheKey(entry.docId, entry.sourcePage)] : undefined;
        const img = pageObj?.images.find((i) => i.id === sel.id);
        if (img) get().deleteNativeImage(sel.pageId, img);
        return;
      }
      commitEdit((draft) => {
        if (sel.kind === "addedText") {
          draft.addedTexts = draft.addedTexts.filter((t) => t.id !== sel.id);
        } else if (sel.kind === "addedImage") {
          draft.addedImages = draft.addedImages.filter((i) => i.id !== sel.id);
        } else if (sel.kind === "addedShape") {
          draft.addedShapes = draft.addedShapes.filter((s) => s.id !== sel.id);
        } else if (sel.kind === "addedAnnotation") {
          draft.addedAnnotations = draft.addedAnnotations.filter((a) => a.id !== sel.id);
        }
      });
      set({ selected: null });
    },

    copySelected: () => {
      const sel = get().selected;
      if (!sel) return;
      const { edits } = get();
      if (sel.kind === "addedText") {
        const item = edits.addedTexts.find((t) => t.id === sel.id);
        if (item) set({ clipboard: { kind: "addedText", data: structuredClone(item) } });
      } else if (sel.kind === "addedImage") {
        const item = edits.addedImages.find((i) => i.id === sel.id);
        if (item) set({ clipboard: { kind: "addedImage", data: structuredClone(item) } });
      } else if (sel.kind === "addedShape") {
        const item = edits.addedShapes.find((s) => s.id === sel.id);
        if (item) set({ clipboard: { kind: "addedShape", data: structuredClone(item) } });
      } else if (sel.kind === "addedAnnotation") {
        const item = edits.addedAnnotations.find((a) => a.id === sel.id);
        if (item) set({ clipboard: { kind: "addedAnnotation", data: structuredClone(item) } });
      }
    },

    pasteClipboard: () => {
      const clip = get().clipboard;
      const pageId = get().currentPageId;
      if (!clip || !pageId) return;
      if (clip.kind === "addedText") {
        const id = nextId("txt");
        const copy: AddedTextBox = {
          ...structuredClone(clip.data),
          id,
          pageId,
          x: clip.data.x + 16,
          y: Math.max(10, clip.data.y - 16),
        };
        commitEdit((draft) => {
          draft.addedTexts.push(copy);
        });
        set({ selected: { kind: "addedText", id } });
      } else if (clip.kind === "addedImage") {
        const id = nextId("img");
        const copy: AddedImageObject = {
          ...structuredClone(clip.data),
          id,
          pageId,
          x: clip.data.x + 16,
          y: Math.max(10, clip.data.y - 16),
        };
        commitEdit((draft) => {
          draft.addedImages.push(copy);
        });
        set({ selected: { kind: "addedImage", id } });
      } else if (clip.kind === "addedShape") {
        const id = nextId("shp");
        const copy: AddedShapeObject = {
          ...structuredClone(clip.data),
          id,
          pageId,
          x: clip.data.x + 16,
          y: Math.max(10, clip.data.y - 16),
        };
        commitEdit((draft) => {
          draft.addedShapes.push(copy);
        });
        set({ selected: { kind: "addedShape", id } });
      } else if (clip.kind === "addedAnnotation") {
        const id = nextId("ann");
        const copy: AddedAnnotationObject = {
          ...structuredClone(clip.data),
          id,
          pageId,
          x: clip.data.x + 16,
          y: Math.max(10, clip.data.y - 16),
        };
        commitEdit((draft) => {
          draft.addedAnnotations.push(copy);
        });
        set({ selected: { kind: "addedAnnotation", id } });
      }
    },

    undo: () => {
      const { undoStack, edits, redoStack, savedPagesSignature } = get();
      if (undoStack.length === 0) return;
      const prev = undoStack[undoStack.length - 1];
      const currentId = get().currentPageId;
      const nextIdx = Math.max(
        0,
        Math.min(
          prev.pages.length - 1,
          currentId ? Math.max(0, prev.pages.findIndex((p) => p.id === currentId)) : 0,
        ),
      );
      set({
        edits: prev,
        undoStack: undoStack.slice(0, -1),
        redoStack: [...redoStack, cloneSnapshot(edits)],
        hasUnsavedChanges: isSnapshotDirty(prev, savedPagesSignature),
        currentPage: nextIdx + 1,
        currentPageId: prev.pages[nextIdx]?.id ?? null,
        selected: null,
      });
    },

    redo: () => {
      const { redoStack, edits, undoStack, savedPagesSignature } = get();
      if (redoStack.length === 0) return;
      const next = redoStack[redoStack.length - 1];
      const currentId = get().currentPageId;
      const nextIdx = Math.max(
        0,
        Math.min(
          next.pages.length - 1,
          currentId ? Math.max(0, next.pages.findIndex((p) => p.id === currentId)) : 0,
        ),
      );
      set({
        edits: next,
        redoStack: redoStack.slice(0, -1),
        undoStack: [...undoStack, cloneSnapshot(edits)],
        hasUnsavedChanges: isSnapshotDirty(next, savedPagesSignature),
        currentPage: nextIdx + 1,
        currentPageId: next.pages[nextIdx]?.id ?? null,
        selected: null,
      });
    },

    saveAsDialog: async () => {
      const info = get().docInfo;
      if (!info || get().saving) return;

      const defaultName = info.name.replace(/\.pdf$/i, "") + "_edited.pdf";
      const dest = await save({
        title: "另存編輯後的 PDF",
        defaultPath: defaultName,
        filters: [{ name: "PDF 文件", extensions: ["pdf"] }],
      });
      if (!dest) return;

      set({ saving: true, error: null, statusMessage: "正在寫入並驗證 PDF..." });
      try {
        const { edits } = get();
        const pageNumberById = new Map<string, number>();
        edits.pages.forEach((p, idx) => {
          pageNumberById.set(p.id, idx + 1);
        });

        const pagePlan = edits.pages.map((p) => ({
          sourcePath: p.sourcePath,
          sourcePage: p.sourcePage,
          rotationDelta: p.rotationDelta,
        }));

        const textEdits = Object.values(edits.textEdits)
          .filter((te) => pageNumberById.has(te.pageId))
          .map((te) => ({
            pageNumber: pageNumberById.get(te.pageId)!,
            opIndex: te.opIndex,
            opIndices: te.opIndices,
            x: te.x,
            y: te.y,
            newText: te.newText,
            fontPath: te.fontPath,
            fontSize: te.fontSize,
            matrixScale: te.matrixScale,
            lineHeight: te.lineHeight ?? te.fontSize * 1.25,
            color: te.color,
            deleted: te.deleted,
          }));

        const imageEdits = Object.values(edits.imageEdits)
          .filter((ie) => pageNumberById.has(ie.pageId))
          .map((ie) => ({
            pageNumber: pageNumberById.get(ie.pageId)!,
            opIndex: ie.opIndex,
            x: ie.x,
            y: ie.y,
            width: ie.width,
            height: ie.height,
            deleted: ie.deleted,
          }));

        const addedTexts = edits.addedTexts
          .filter((t) => pageNumberById.has(t.pageId))
          .map((t) => ({
            id: t.id,
            pageNumber: pageNumberById.get(t.pageId)!,
            x: t.x,
            y: t.y,
            width: t.width,
            height: t.height,
            text: t.text,
            fontPath: t.fontPath,
            fontSize: t.fontSize,
            color: t.color,
            align: t.align,
            rotation: t.rotation,
          }));

        const addedImages = edits.addedImages
          .filter((img) => pageNumberById.has(img.pageId))
          .map((img) => ({
            id: img.id,
            pageNumber: pageNumberById.get(img.pageId)!,
            sourcePath: img.sourcePath,
            x: img.x,
            y: img.y,
            width: img.width,
            height: img.height,
            rotation: img.rotation,
            cropTop: img.cropTop,
            cropRight: img.cropRight,
            cropBottom: img.cropBottom,
            cropLeft: img.cropLeft,
          }));

        const addedShapes = edits.addedShapes
          .filter((sh) => pageNumberById.has(sh.pageId))
          .map((sh) => ({
            id: sh.id,
            pageNumber: pageNumberById.get(sh.pageId)!,
            kind: sh.kind,
            x: sh.x,
            y: sh.y,
            width: sh.width,
            height: sh.height,
            strokeColor: sh.strokeColor,
            fillColor: sh.fillColor,
            strokeWidth: sh.strokeWidth,
            rotation: sh.rotation,
          }));

        const addedAnnotations = edits.addedAnnotations
          .filter((an) => pageNumberById.has(an.pageId))
          .map((an) => ({
            id: an.id,
            pageNumber: pageNumberById.get(an.pageId)!,
            kind: an.kind,
            x: an.x,
            y: an.y,
            width: an.width,
            height: an.height,
            contents: an.contents,
            color: an.color,
            author: an.author,
          }));

        const result = await invoke<EditorSaveResult>("editor_save_document", {
          payload: {
            sourcePath: info.path,
            outputPath: dest,
            pagePlan,
            textEdits,
            imageEdits,
            addedTexts,
            addedImages,
            addedShapes,
            addedAnnotations,
          },
        });
        const warnText =
          result.warnings.length > 0 ? `（提示：${result.warnings.join(" ")}）` : "";
        set({
          saving: false,
          hasUnsavedChanges: false,
          savedPagesSignature: computePagesSignature(edits.pages),
          lastSavedPath: result.outputPath,
          statusMessage: `已另存並驗證完成（${result.pageCount} 頁）${warnText}`,
        });
      } catch (err) {
        set({
          saving: false,
          error: String(err),
          statusMessage: null,
        });
      }
    },

    requestDiscardConfirmation: () => {
      return new Promise<boolean>((resolve) => {
        discardResolver = resolve;
        set({ discardModalOpen: true });
      });
    },

    resolveDiscardConfirmation: (discard: boolean) => {
      set({ discardModalOpen: false });
      const resolver = discardResolver;
      discardResolver = null;
      if (resolver) resolver(discard);
    },
  };
});

export function getEditorPageCacheKey(docId: string, sourcePage: number): string {
  return pageCacheKey(docId, sourcePage);
}
