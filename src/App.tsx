import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { useAppStore } from "./store/useAppStore";
import HomePage from "./pages/HomePage";
import CompressPage from "./pages/CompressPage";
import MergePage from "./pages/MergePage";
import SplitPage from "./pages/SplitPage";
import SettingsPage from "./pages/SettingsPage";
import type {
  BatchFinishedEvent,
  CompressionProgressEvent,
  MergeFinishedEvent,
  SplitFinishedEvent,
  SplitProgressEvent,
} from "./types";

export default function App() {
  const page = useAppStore((s) => s.page);
  const setPage = useAppStore((s) => s.setPage);
  const refreshHealth = useAppStore((s) => s.refreshHealth);
  const addPdfPaths = useAppStore((s) => s.addPdfPaths);
  const addMergePaths = useAppStore((s) => s.addMergePaths);
  const setSplitPath = useAppStore((s) => s.setSplitPath);
  const handleProgressEvent = useAppStore((s) => s.handleProgressEvent);
  const handleBatchFinished = useAppStore((s) => s.handleBatchFinished);
  const handleMergeFinished = useAppStore((s) => s.handleMergeFinished);
  const handleSplitProgress = useAppStore((s) => s.handleSplitProgress);
  const handleSplitFinished = useAppStore((s) => s.handleSplitFinished);

  const activeBatchId = useAppStore((s) => s.activeBatchId);
  const activeMergeJobId = useAppStore((s) => s.activeMergeJobId);
  const activeSplitJobId = useAppStore((s) => s.activeSplitJobId);
  const health = useAppStore((s) => s.health);

  const [isDragging, setIsDragging] = useState(false);

  useEffect(() => {
    void refreshHealth();
  }, [refreshHealth]);

  useEffect(() => {
    let unlistenProgress: (() => void) | undefined;
    let unlistenFinished: (() => void) | undefined;
    let unlistenMergeFinished: (() => void) | undefined;
    let unlistenSplitProgress: (() => void) | undefined;
    let unlistenSplitFinished: (() => void) | undefined;
    let unlistenDragDrop: (() => void) | undefined;

    async function setupListeners() {
      unlistenProgress = await listen<CompressionProgressEvent>(
        "compression-progress",
        (event) => handleProgressEvent(event.payload),
      );

      unlistenFinished = await listen<BatchFinishedEvent>(
        "compression-batch-finished",
        (event) => handleBatchFinished(event.payload),
      );

      unlistenMergeFinished = await listen<MergeFinishedEvent>(
        "merge-finished",
        (event) => handleMergeFinished(event.payload),
      );

      unlistenSplitProgress = await listen<SplitProgressEvent>(
        "split-progress",
        (event) => handleSplitProgress(event.payload),
      );

      unlistenSplitFinished = await listen<SplitFinishedEvent>(
        "split-finished",
        (event) => handleSplitFinished(event.payload),
      );

      unlistenDragDrop = await getCurrentWebview().onDragDropEvent((event) => {
        if (event.payload.type === "over" || event.payload.type === "enter") {
          setIsDragging(true);
        } else if (event.payload.type === "leave") {
          setIsDragging(false);
        } else if (event.payload.type === "drop") {
          setIsDragging(false);
          const droppedPaths = event.payload.paths;
          if (droppedPaths.length === 0) return;

          const state = useAppStore.getState();
          if (state.page === "merge") {
            if (!state.activeMergeJobId) {
              void addMergePaths(droppedPaths);
            }
          } else if (state.page === "split") {
            if (!state.activeSplitJobId) {
              void setSplitPath(droppedPaths[0]);
            }
          } else {
            if (!state.activeBatchId) {
              void addPdfPaths(droppedPaths).then(() => {
                if (useAppStore.getState().page === "home") {
                  setPage("compress");
                }
              });
            }
          }
        }
      });
    }

    void setupListeners();

    return () => {
      unlistenProgress?.();
      unlistenFinished?.();
      unlistenMergeFinished?.();
      unlistenSplitProgress?.();
      unlistenSplitFinished?.();
      unlistenDragDrop?.();
    };
  }, [
    addMergePaths,
    addPdfPaths,
    handleBatchFinished,
    handleMergeFinished,
    handleProgressEvent,
    handleSplitFinished,
    handleSplitProgress,
    setPage,
    setSplitPath,
  ]);

  return (
    <div className="app-shell">
      <aside className="sidebar" aria-label="主導覽">
        <div className="sidebar-brand">
          <div className="sidebar-title">PDF Toolbox</div>
          <div className="sidebar-subtitle">
            {health ? `v${health.appVersion}` : "桌面工具"}
          </div>
        </div>

        <nav className="nav-group">
          <button
            type="button"
            className={`nav-item ${page === "home" ? "active" : ""}`}
            onClick={() => setPage("home")}
          >
            <span>首頁</span>
          </button>
          <button
            type="button"
            className={`nav-item ${page === "compress" ? "active" : ""}`}
            onClick={() => setPage("compress")}
          >
            <span>PDF 壓縮</span>
            {activeBatchId && <span className="nav-tag">處理中</span>}
          </button>
          <button
            type="button"
            className={`nav-item ${page === "merge" ? "active" : ""}`}
            onClick={() => setPage("merge")}
          >
            <span>PDF 合併</span>
            {activeMergeJobId && <span className="nav-tag">處理中</span>}
          </button>
          <button
            type="button"
            className={`nav-item ${page === "split" ? "active" : ""}`}
            onClick={() => setPage("split")}
          >
            <span>PDF 分割</span>
            {activeSplitJobId && <span className="nav-tag">處理中</span>}
          </button>
        </nav>

        <div className="nav-group" aria-label="規劃中功能">
          <div className="nav-section-label">後續版本</div>
          <button type="button" className="nav-item" disabled>
            <span>頁面管理</span>
            <span className="nav-tag">尚未提供</span>
          </button>
          <button type="button" className="nav-item" disabled>
            <span>PDF 轉換</span>
            <span className="nav-tag">尚未提供</span>
          </button>
          <button type="button" className="nav-item" disabled>
            <span>PDF 安全</span>
            <span className="nav-tag">尚未提供</span>
          </button>
        </div>

        <div className="sidebar-footer">
          <button
            type="button"
            className={`nav-item ${page === "settings" ? "active" : ""}`}
            onClick={() => setPage("settings")}
          >
            <span>設定</span>
          </button>
        </div>
      </aside>

      <main className="workspace">
        {page === "home" && <HomePage isDragging={isDragging} />}
        {page === "compress" && <CompressPage isDragging={isDragging} />}
        {page === "merge" && <MergePage isDragging={isDragging} />}
        {page === "split" && <SplitPage isDragging={isDragging} />}
        {page === "settings" && <SettingsPage />}
      </main>
    </div>
  );
}
