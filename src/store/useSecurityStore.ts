import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import type {
  EncryptPermissions,
  PdfInfoResult,
  SecurityFinishedEvent,
  SecurityTab,
} from "../types";
import { useAppStore } from "./useAppStore";
import {
  buildEditPayload,
  draftFromInfo,
  hasDraftErrors,
  isDraftDirty,
  parseKeywords,
  validateDraft,
  type DraftCustomProperty,
  type MetadataDraft,
} from "../utils/metadata";

let pendingDiscardResolvers: Array<(discard: boolean) => void> = [];
let customCounter = 0;

export const DEFAULT_PERMISSIONS: EncryptPermissions = {
  print: "full",
  extract: true,
  modify: true,
  annotate: true,
  assemble: true,
};

export function hasRestrictions(p: EncryptPermissions): boolean {
  return p.print !== "full" || !p.extract || !p.modify || !p.annotate || !p.assemble;
}

export interface SecurityResult {
  action: "encrypt" | "decrypt";
  outputPath: string;
  pageCount: number | null;
  sizeBytes: number | null;
}

/**
 * Passwords live only in this in-memory store. They are never written to localStorage,
 * logs, or the recent-task history, and are wiped when the file is closed or a job succeeds.
 */
interface SecurityState {
  tab: SecurityTab;
  filePath: string | null;
  info: PdfInfoResult | null;
  inspecting: boolean;
  sourcePassword: string;

  /** Editable PDF properties: `draft` is the form, `baseline` the last saved/loaded state. */
  draft: MetadataDraft | null;
  baseline: MetadataDraft | null;
  hasUnsavedChanges: boolean;
  saving: boolean;
  saveError: string | null;
  saveNotice: string | null;
  discardModalOpen: boolean;

  userPassword: string;
  confirmPassword: string;
  ownerPassword: string;
  permissions: EncryptPermissions;
  outputDir: string | null;

  activeJobId: string | null;
  result: SecurityResult | null;
  error: string | null;
  cancelled: boolean;

  setTab: (tab: SecurityTab) => void;
  openFile: (path: string) => Promise<void>;
  unlock: () => Promise<void>;
  closeFile: () => Promise<void>;
  patchDraft: (patch: Partial<MetadataDraft>) => void;
  addKeyword: (word: string) => void;
  removeKeyword: (word: string) => void;
  addCustom: () => string;
  patchCustom: (id: string, patch: Partial<DraftCustomProperty>) => void;
  removeCustom: (id: string) => void;
  resetDraft: () => void;
  saveMetadata: () => Promise<void>;
  requestDiscardConfirmation: () => Promise<boolean>;
  resolveDiscardConfirmation: (discard: boolean) => void;
  setSourcePassword: (value: string) => void;
  setUserPassword: (value: string) => void;
  setConfirmPassword: (value: string) => void;
  setOwnerPassword: (value: string) => void;
  setPermissions: (patch: Partial<EncryptPermissions>) => void;
  setOutputDir: (dir: string | null) => void;
  startJob: (action: "encrypt" | "decrypt") => Promise<void>;
  cancelJob: () => Promise<void>;
  handleFinished: (event: SecurityFinishedEvent) => void;
}

const clearedForm = {
  sourcePassword: "",
  userPassword: "",
  confirmPassword: "",
  ownerPassword: "",
  permissions: DEFAULT_PERMISSIONS,
};

function messageOf(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

async function inspect(path: string, password: string): Promise<PdfInfoResult> {
  return invoke<PdfInfoResult>("inspect_pdf_info", {
    path,
    password: password.length > 0 ? password : null,
  });
}

export const useSecurityStore = create<SecurityState>((set, get) => ({
  tab: "info",
  filePath: null,
  info: null,
  inspecting: false,

  ...clearedForm,
  draft: null,
  baseline: null,
  hasUnsavedChanges: false,
  saving: false,
  saveError: null,
  saveNotice: null,
  discardModalOpen: false,
  outputDir: null,

  activeJobId: null,
  result: null,
  error: null,
  cancelled: false,

  setTab: (tab) => set({ tab, error: null, result: null, cancelled: false }),

  openFile: async (path) => {
    if (get().activeJobId || get().saving) return;
    if (!path.toLowerCase().endsWith(".pdf")) {
      set({ error: "請選取副檔名為 .pdf 的檔案。" });
      return;
    }
    if (get().hasUnsavedChanges && !(await get().requestDiscardConfirmation())) return;
    set({
      filePath: path,
      info: null,
      inspecting: true,
      error: null,
      result: null,
      cancelled: false,
      draft: null,
      baseline: null,
      hasUnsavedChanges: false,
      saveError: null,
      saveNotice: null,
      ...clearedForm,
    });
    try {
      const info = await inspect(path, "");
      const draft = draftFromInfo(info);
      set({
        info,
        inspecting: false,
        error: info.status === "error" ? info.error : null,
        draft,
        baseline: draft,
      });
    } catch (err) {
      set({ inspecting: false, filePath: null, info: null, error: messageOf(err) });
    }
  },

  unlock: async () => {
    const { filePath, sourcePassword } = get();
    if (!filePath || sourcePassword.length === 0) return;
    set({ inspecting: true, error: null });
    try {
      const info = await inspect(filePath, sourcePassword);
      const s = get();
      if (s.hasUnsavedChanges) {
        // Keep the user's edits; only refresh what we know about the document's protection.
        set(
          info.status === "ok"
            ? { info, inspecting: false }
            : { inspecting: false, error: info.error ?? "密碼不正確，請重新輸入。" },
        );
      } else {
        const draft = draftFromInfo(info);
        set({ info, inspecting: false, draft, baseline: draft });
      }
    } catch (err) {
      set({ inspecting: false, error: messageOf(err) });
    }
  },

  closeFile: async () => {
    if (get().activeJobId || get().saving) return;
    if (get().hasUnsavedChanges && !(await get().requestDiscardConfirmation())) return;
    set({
      filePath: null,
      info: null,
      inspecting: false,
      error: null,
      result: null,
      cancelled: false,
      draft: null,
      baseline: null,
      hasUnsavedChanges: false,
      saveError: null,
      saveNotice: null,
      ...clearedForm,
    });
  },

  patchDraft: (patch) =>
    set((s) => {
      if (!s.draft) return s;
      const draft = { ...s.draft, ...patch };
      return {
        draft,
        hasUnsavedChanges: isDraftDirty(draft, s.baseline),
        saveError: null,
        saveNotice: null,
      };
    }),

  addKeyword: (word) =>
    set((s) => {
      if (!s.draft) return s;
      const merged = parseKeywords([...s.draft.keywords, word].join(","));
      const draft = { ...s.draft, keywords: merged };
      return { draft, hasUnsavedChanges: isDraftDirty(draft, s.baseline), saveNotice: null };
    }),

  removeKeyword: (word) =>
    set((s) => {
      if (!s.draft) return s;
      const draft = { ...s.draft, keywords: s.draft.keywords.filter((k) => k !== word) };
      return { draft, hasUnsavedChanges: isDraftDirty(draft, s.baseline), saveNotice: null };
    }),

  addCustom: () => {
    const id = `new-${++customCounter}`;
    set((s) => {
      if (!s.draft) return s;
      const draft = { ...s.draft, custom: [...s.draft.custom, { id, key: "", value: "" }] };
      return { draft, hasUnsavedChanges: isDraftDirty(draft, s.baseline), saveNotice: null };
    });
    return id;
  },

  patchCustom: (id, patch) =>
    set((s) => {
      if (!s.draft) return s;
      const draft = {
        ...s.draft,
        custom: s.draft.custom.map((c) => (c.id === id ? { ...c, ...patch } : c)),
      };
      return {
        draft,
        hasUnsavedChanges: isDraftDirty(draft, s.baseline),
        saveError: null,
        saveNotice: null,
      };
    }),

  removeCustom: (id) =>
    set((s) => {
      if (!s.draft) return s;
      const draft = { ...s.draft, custom: s.draft.custom.filter((c) => c.id !== id) };
      return { draft, hasUnsavedChanges: isDraftDirty(draft, s.baseline), saveNotice: null };
    }),

  resetDraft: () =>
    set((s) => ({
      draft: s.baseline,
      hasUnsavedChanges: false,
      saveError: null,
      saveNotice: null,
    })),

  saveMetadata: async () => {
    const s = get();
    if (!s.draft || !s.info || !s.filePath || s.saving || !s.hasUnsavedChanges) return;
    const errors = validateDraft(s.draft, s.info.metadata?.reservedKeys ?? []);
    if (hasDraftErrors(errors)) {
      set({ saveError: "請先修正標示的欄位錯誤。" });
      return;
    }
    set({ saving: true, saveError: null, saveNotice: null });
    try {
      const fresh = await invoke<PdfInfoResult>("save_pdf_metadata", {
        request: {
          path: s.filePath,
          password: s.sourcePassword.length > 0 ? s.sourcePassword : null,
          edit: buildEditPayload(s.draft),
        },
      });
      const draft = draftFromInfo(fresh);
      set({
        info: fresh,
        draft,
        baseline: draft,
        hasUnsavedChanges: false,
        saving: false,
        saveNotice: "已儲存並驗證，變更已寫入原檔案。",
      });
    } catch (err) {
      set({ saving: false, saveError: messageOf(err) });
    }
  },

  requestDiscardConfirmation: () => {
    if (!get().hasUnsavedChanges) return Promise.resolve(true);
    return new Promise<boolean>((resolve) => {
      pendingDiscardResolvers.push(resolve);
      set({ discardModalOpen: true });
    });
  },

  resolveDiscardConfirmation: (discard) => {
    const resolvers = pendingDiscardResolvers;
    pendingDiscardResolvers = [];
    set({ discardModalOpen: false });
    if (discard) {
      set((s) => ({
        draft: s.baseline,
        hasUnsavedChanges: false,
        saveError: null,
        saveNotice: null,
      }));
    }
    for (const resolve of resolvers) resolve(discard);
  },

  setSourcePassword: (value) => set({ sourcePassword: value, error: null }),
  setUserPassword: (value) => set({ userPassword: value, error: null }),
  setConfirmPassword: (value) => set({ confirmPassword: value, error: null }),
  setOwnerPassword: (value) => set({ ownerPassword: value, error: null }),
  setPermissions: (patch) =>
    set((s) => ({ permissions: { ...s.permissions, ...patch }, error: null })),
  setOutputDir: (dir) => set({ outputDir: dir, error: null }),

  startJob: async (action) => {
    const s = get();
    if (s.activeJobId || !s.filePath) return;

    const jobId = crypto.randomUUID();
    const outputDir = s.outputDir ?? useAppStore.getState().defaultOutputDir;
    const sourcePassword = s.sourcePassword.length > 0 ? s.sourcePassword : null;

    set({ activeJobId: jobId, error: null, result: null, cancelled: false });
    try {
      await invoke<string>("start_security_job", {
        request:
          action === "encrypt"
            ? {
                jobId,
                inputPath: s.filePath,
                outputDir,
                sourcePassword,
                action: "encrypt",
                userPassword: s.userPassword,
                ownerPassword: s.ownerPassword,
                permissions: s.permissions,
              }
            : {
                jobId,
                inputPath: s.filePath,
                outputDir,
                sourcePassword,
                action: "decrypt",
              },
      });
    } catch (err) {
      set({ activeJobId: null, error: messageOf(err) });
    }
  },

  cancelJob: async () => {
    const jobId = get().activeJobId;
    if (!jobId) return;
    try {
      await invoke<boolean>("cancel_task", { taskId: jobId });
    } catch (err) {
      set({ error: messageOf(err) });
    }
  },

  handleFinished: (event) => {
    const state = get();
    if (state.activeJobId !== event.jobId) return;

    if (event.status === "success" && event.outputPath) {
      useAppStore.getState().recordRecentTask({
        id: event.jobId,
        timestamp: new Date().toISOString(),
        tool: "security",
        fileName: state.info?.fileName ?? "PDF",
        detail: event.action === "encrypt" ? "加密 (AES-256)" : "已移除密碼",
        outputPath: event.outputPath,
      });
      set({
        activeJobId: null,
        result: {
          action: event.action,
          outputPath: event.outputPath,
          pageCount: event.pageCount,
          sizeBytes: event.sizeBytes,
        },
        // New-password fields are wiped; the source password stays only in memory until the file
        // is closed so follow-up actions on the same document keep working.
        userPassword: "",
        confirmPassword: "",
        ownerPassword: "",
      });
      return;
    }

    set({
      activeJobId: null,
      cancelled: event.status === "cancelled",
      error: event.status === "error" ? event.error : null,
      // Wrong/missing source password: clear only the source password so the user can retry.
      ...(event.errorKind === "wrongPassword" || event.errorKind === "needsPassword"
        ? { sourcePassword: "" }
        : {}),
    });
  },
}));
