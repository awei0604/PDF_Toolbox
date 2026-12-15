import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { releasePdfDocument } from "../utils/pdfDocCache";
import type { PreviewDocMeta } from "../types";

export type EditorTool =
  | "select"
  | "text"
  | "image"
  | "rect"
  | "line"
  | "ellipse"
  | "annotation";

export interface FontInfo {
  id: string;
  family: string;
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
  pageNumber: number;
  opIndex: number;
  opIndices: number[];
  x: number;
  y: number;
  newText: string;
  fontPath: string | null;
  fontSize: number;
  matrixScale: number;
  color: string;
  deleted: boolean;
}

export interface NativeImageEdit {
  pageNumber: number;
  opIndex: number;
  x: number;
  y: number;
  width: number;
  height: number;
  deleted: boolean;
}

export interface AddedTextBox {
  id: string;
  pageNumber: number;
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
  pageNumber: number;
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
  pageNumber: number;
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
  pageNumber: number;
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
  | { kind: "nativeText"; id: string; pageNumber: number; opIndex: number }
  | { kind: "nativeImage"; id: string; pageNumber: number; opIndex: number }
  | { kind: "addedText"; id: string }
  | { kind: "addedImage"; id: string }
  | { kind: "addedShape"; id: string }
  | { kind: "addedAnnotation"; id: string };

interface EditSnapshot {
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
    textEdits: structuredClone(s.textEdits),
    imageEdits: structuredClone(s.imageEdits),
    addedTexts: structuredClone(s.addedTexts),
    addedImages: structuredClone(s.addedImages),
    addedShapes: structuredClone(s.addedShapes),
    addedAnnotations: structuredClone(s.addedAnnotations),
  };
}

function isSnapshotDirty(s: EditSnapshot): boolean {
  return (
    Object.keys(s.textEdits).length > 0 ||
    Object.keys(s.imageEdits).length > 0 ||
    s.addedTexts.length > 0 ||
    s.addedImages.length > 0 ||
    s.addedShapes.length > 0 ||
    s.addedAnnotations.length > 0
  );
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
  currentPage: number;
  zoom: number;
  activeTool: EditorTool;
  loadingDoc: boolean;
  loadingPage: boolean;
  saving: boolean;
  error: string | null;
  statusMessage: string | null;
  lastSavedPath: string | null;

  // Per-page inspected objects cache
  pageObjects: Record<number, EditorPageObjects>;

  // Fonts
  fonts: FontInfo[];
  fontsLoaded: boolean;
  defaultFontPath: string | null;

  // Current edits & undo/redo stacks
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
  setCurrentPage: (page: number) => Promise<void>;
  setZoom: (zoom: number) => void;
  setActiveTool: (tool: EditorTool) => void;
  setSelected: (sel: SelectedItem | null) => void;
  setError: (err: string | null) => void;

  // Editing mutations (all recorded in undo stack)
  updateNativeText: (run: EditorTextRun, patch: Partial<NativeTextEdit>) => void;
  deleteNativeText: (run: EditorTextRun) => void;
  updateNativeImage: (img: EditorImageObject, patch: Partial<NativeImageEdit>) => void;
  deleteNativeImage: (img: EditorImageObject) => void;

  addTextBox: (pageNumber: number, x: number, y: number) => void;
  updateAddedText: (id: string, patch: Partial<AddedTextBox>) => void;
  addImageFromDialog: (pageNumber: number, x: number, y: number) => Promise<void>;
  updateAddedImage: (id: string, patch: Partial<AddedImageObject>) => void;
  addShape: (
    pageNumber: number,
    kind: "rect" | "line" | "ellipse",
    x: number,
    y: number,
    width: number,
    height: number,
  ) => void;
  updateAddedShape: (id: string, patch: Partial<AddedShapeObject>) => void;
  addAnnotation: (pageNumber: number, x: number, y: number) => void;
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
      hasUnsavedChanges: isSnapshotDirty(nextSnapshot),
      statusMessage: null,
    });
  }

  return {
    docInfo: null,
    previewHandle: null,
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

      const prevHandle = get().previewHandle;
      if (prevHandle) {
        void releasePdfDocument(prevHandle.docId);
        void invoke("release_preview_pdfs", { docIds: [prevHandle.docId] }).catch(() => {});
      }

      set({
        loadingDoc: true,
        error: null,
        statusMessage: null,
        selected: null,
        pageObjects: {},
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
            loadingDoc: false,
            error: info.warnings[0] ?? "此 PDF 受密碼保護，無法直接編輯。",
          });
          return;
        }

        const handle = await invoke<PreviewDocMeta>("open_preview_pdf", { path });
        set({
          docInfo: info,
          previewHandle: handle,
          currentPage: 1,
          zoom: 1.0,
          activeTool: "select",
          loadingDoc: false,
        });

        await get().setCurrentPage(1);
      } catch (err) {
        set({
          docInfo: null,
          previewHandle: null,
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
      const prevHandle = get().previewHandle;
      if (prevHandle) {
        void releasePdfDocument(prevHandle.docId);
        void invoke("release_preview_pdfs", { docIds: [prevHandle.docId] }).catch(() => {});
      }
      set({
        docInfo: null,
        previewHandle: null,
        currentPage: 1,
        pageObjects: {},
        edits: emptySnapshot(),
        undoStack: [],
        redoStack: [],
        hasUnsavedChanges: false,
        selected: null,
        error: null,
        statusMessage: null,
        lastSavedPath: null,
      });
    },

    setCurrentPage: async (page: number) => {
      const info = get().docInfo;
      if (!info) return;
      const clamped = Math.max(1, Math.min(info.pageCount, page));
      set({ currentPage: clamped, selected: null });

      if (get().pageObjects[clamped]) return;

      set({ loadingPage: true });
      try {
        const objs = await invoke<EditorPageObjects>("editor_inspect_page", {
          path: info.path,
          pageNumber: clamped,
        });
        set((s) => ({
          pageObjects: { ...s.pageObjects, [clamped]: objs },
          loadingPage: false,
        }));
      } catch (err) {
        set({ loadingPage: false, error: `無法解析第 ${clamped} 頁物件：${String(err)}` });
      }
    },

    setZoom: (zoom: number) => {
      set({ zoom: Math.max(0.5, Math.min(2.5, Math.round(zoom * 100) / 100)) });
    },

    setActiveTool: (tool: EditorTool) => {
      set({ activeTool: tool });
    },

    setSelected: (sel: SelectedItem | null) => {
      set({ selected: sel });
    },

    setError: (err: string | null) => set({ error: err }),

    updateNativeText: (run, patch) => {
      commitEdit((draft) => {
        const prev = draft.textEdits[run.id] ?? {
          pageNumber: run.pageNumber,
          opIndex: run.opIndex,
          opIndices: run.opIndices,
          x: run.x,
          y: run.y,
          newText: run.text,
          fontPath: null,
          fontSize: run.fontSize,
          matrixScale: run.matrixScale ?? 1.0,
          color: run.color,
          deleted: false,
        };
        const merged: NativeTextEdit = { ...prev, ...patch };
        // If text has non-ASCII and no fontPath chosen yet, auto-select default CJK font
        if (!merged.fontPath && /[^\x00-\x7F]/.test(merged.newText)) {
          merged.fontPath = get().defaultFontPath;
        }
        draft.textEdits[run.id] = merged;
      });
    },

    deleteNativeText: (run) => {
      commitEdit((draft) => {
        draft.textEdits[run.id] = {
          pageNumber: run.pageNumber,
          opIndex: run.opIndex,
          opIndices: run.opIndices,
          x: run.x,
          y: run.y,
          newText: "",
          fontPath: null,
          fontSize: run.fontSize,
          matrixScale: run.matrixScale ?? 1.0,
          color: run.color,
          deleted: true,
        };
      });
      set({ selected: null });
    },

    updateNativeImage: (img, patch) => {
      commitEdit((draft) => {
        const prev = draft.imageEdits[img.id] ?? {
          pageNumber: img.pageNumber,
          opIndex: img.opIndex,
          x: img.x,
          y: img.y,
          width: img.width,
          height: img.height,
          deleted: false,
        };
        draft.imageEdits[img.id] = { ...prev, ...patch };
      });
    },

    deleteNativeImage: (img) => {
      commitEdit((draft) => {
        draft.imageEdits[img.id] = {
          pageNumber: img.pageNumber,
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

    addTextBox: (pageNumber, x, y) => {
      const id = nextId("txt");
      const item: AddedTextBox = {
        id,
        pageNumber,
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

    addImageFromDialog: async (pageNumber, x, y) => {
      const selected = await open({
        multiple: false,
        title: "選擇要插入的圖片 (PNG / JPG)",
        filters: [{ name: "圖片檔案", extensions: ["png", "jpg", "jpeg"] }],
      });
      if (!selected || typeof selected !== "string") return;
      const parts = selected.split(/[\\/]/);
      const previewName = parts[parts.length - 1] ?? "image";
      try {
        const preview = await invoke<{ dataUrl: string; width: number; height: number }>(
          "editor_read_image_preview",
          { path: selected },
        );
        const maxDim = 180;
        const aspect = preview.width > 0 && preview.height > 0 ? preview.width / preview.height : 4 / 3;
        const width = aspect >= 1 ? maxDim : Math.round(maxDim * aspect);
        const height = aspect >= 1 ? Math.round(maxDim / aspect) : maxDim;
        const id = nextId("img");
        const item: AddedImageObject = {
          id,
          pageNumber,
          sourcePath: selected,
          previewName,
          previewDataUrl: preview.dataUrl,
          x,
          y: Math.max(0, y - height),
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

    addShape: (pageNumber, kind, x, y, width, height) => {
      const id = nextId("shp");
      const item: AddedShapeObject = {
        id,
        pageNumber,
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

    addAnnotation: (pageNumber, x, y) => {
      const id = nextId("ann");
      const item: AddedAnnotationObject = {
        id,
        pageNumber,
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
        const pageObj = get().pageObjects[sel.pageNumber];
        const run = pageObj?.textRuns.find((r) => r.id === sel.id);
        if (run) get().deleteNativeText(run);
        return;
      }
      if (sel.kind === "nativeImage") {
        const pageObj = get().pageObjects[sel.pageNumber];
        const img = pageObj?.images.find((i) => i.id === sel.id);
        if (img) get().deleteNativeImage(img);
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
      if (!clip) return;
      const pageNumber = get().currentPage;
      if (clip.kind === "addedText") {
        const id = nextId("txt");
        const copy: AddedTextBox = {
          ...structuredClone(clip.data),
          id,
          pageNumber,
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
          pageNumber,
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
          pageNumber,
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
          pageNumber,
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
      const { undoStack, edits, redoStack } = get();
      if (undoStack.length === 0) return;
      const prev = undoStack[undoStack.length - 1];
      set({
        edits: prev,
        undoStack: undoStack.slice(0, -1),
        redoStack: [...redoStack, cloneSnapshot(edits)],
        hasUnsavedChanges: isSnapshotDirty(prev),
        selected: null,
      });
    },

    redo: () => {
      const { redoStack, edits, undoStack } = get();
      if (redoStack.length === 0) return;
      const next = redoStack[redoStack.length - 1];
      set({
        edits: next,
        redoStack: redoStack.slice(0, -1),
        undoStack: [...undoStack, cloneSnapshot(edits)],
        hasUnsavedChanges: isSnapshotDirty(next),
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
        const result = await invoke<EditorSaveResult>("editor_save_document", {
          payload: {
            sourcePath: info.path,
            outputPath: dest,
            textEdits: Object.values(edits.textEdits),
            imageEdits: Object.values(edits.imageEdits),
            addedTexts: edits.addedTexts,
            addedImages: edits.addedImages.map((img) => ({
              id: img.id,
              pageNumber: img.pageNumber,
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
            })),
            addedShapes: edits.addedShapes,
            addedAnnotations: edits.addedAnnotations,
          },
        });
        const warnText =
          result.warnings.length > 0 ? `（提示：${result.warnings.join(" ")}）` : "";
        set({
          saving: false,
          hasUnsavedChanges: false,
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
