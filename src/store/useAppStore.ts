import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import type {
  CompressionModeKey,
  NavPage,
  RecentTaskRecord,
  SystemHealthResponse,
} from "../types";

const STORAGE_SETTINGS_KEY = "pdf-toolbox.settings.v1";
const STORAGE_RECENT_KEY = "pdf-toolbox.recent.v1";
const MAX_RECENT_TASKS = 12;

interface PersistedSettings {
  defaultOutputDir: string | null;
  defaultCompressionMode: CompressionModeKey;
}

export function loadPersistedSettings(): PersistedSettings {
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

  defaultOutputDir: string | null;
  defaultCompressionMode: CompressionModeKey;
  recentTasks: RecentTaskRecord[];

  setPage: (page: NavPage) => void;
  refreshHealth: () => Promise<SystemHealthResponse | null>;
  setDefaultOutputDir: (dir: string | null) => void;
  setDefaultCompressionMode: (mode: CompressionModeKey) => void;
  recordRecentTask: (record: RecentTaskRecord) => void;
  clearRecentTasks: () => void;
}

const initialSettings = loadPersistedSettings();

export const useAppStore = create<AppState>((set) => ({
  page: "home",
  health: null,
  healthError: null,
  loadingHealth: false,

  defaultOutputDir: initialSettings.defaultOutputDir,
  defaultCompressionMode: initialSettings.defaultCompressionMode,
  recentTasks: loadRecentTasks(),

  setPage: (page) => set({ page }),

  refreshHealth: async () => {
    set({ loadingHealth: true, healthError: null });
    try {
      const res = await invoke<SystemHealthResponse>("inspect_system_health");
      set({ health: res, loadingHealth: false });
      return res;
    } catch (err) {
      set({
        healthError: err instanceof Error ? err.message : String(err),
        loadingHealth: false,
      });
      return null;
    }
  },

  setDefaultOutputDir: (dir) => {
    set((state) => {
      saveSettings({
        defaultOutputDir: dir,
        defaultCompressionMode: state.defaultCompressionMode,
      });
      return { defaultOutputDir: dir };
    });
  },

  setDefaultCompressionMode: (mode) => {
    set((state) => {
      saveSettings({
        defaultOutputDir: state.defaultOutputDir,
        defaultCompressionMode: mode,
      });
      return { defaultCompressionMode: mode };
    });
  },

  recordRecentTask: (record) => {
    set((state) => {
      const next = [record, ...state.recentTasks.filter((r) => r.id !== record.id)].slice(
        0,
        MAX_RECENT_TASKS,
      );
      saveRecentTasks(next);
      return { recentTasks: next };
    });
  },

  clearRecentTasks: () => {
    saveRecentTasks([]);
    set({ recentTasks: [] });
  },
}));
