import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import UnsavedChangesModal from "./components/UnsavedChangesModal";
import { useAppStore } from "./store/useAppStore";
import { useCompressStore } from "./store/useCompressStore";
import { useConvertStore } from "./store/useConvertStore";
import { useMergeStore } from "./store/useMergeStore";
import { usePageManageStore } from "./store/usePageManageStore";
import { useSplitStore } from "./store/useSplitStore";
import HomePage from "./pages/HomePage";
import CompressPage from "./pages/CompressPage";
import MergePage from "./pages/MergePage";
import SplitPage from "./pages/SplitPage";
import PageManagePage from "./pages/PageManagePage";
import ConvertPage from "./pages/ConvertPage";
import SettingsPage from "./pages/SettingsPage";
import type {
  BatchFinishedEvent,
  CompressionProgressEvent,
  ImagesToPdfFinishedEvent,
  ImagesToPdfProgressEvent,
  MergeFinishedEvent,
  PageComposeFinishedEvent,
  SplitFinishedEvent,
  SplitProgressEvent,
} from "./types";

export default function App() {
  const page = useAppStore((s) => s.page);
  const setPage = useAppStore((s) => s.setPage);
  const refreshHealth = useAppStore((s) => s.refreshHealth);
  const health = useAppStore((s) => s.health);

  const activeBatchId = useCompressStore((s) => s.activeBatchId);
  const activeMergeJobId = useMergeStore((s) => s.activeMergeJobId);
  const activeSplitJobId = useSplitStore((s) => s.activeSplitJobId);
  const activePagesJobId = usePageManageStore((s) => s.activeJobId);
  const hasUnsavedPageEdits = usePageManageStore((s) => s.hasUnsavedChanges);
  const convertBusy = useConvertStore(
    (s) => s.isRunningLocal || s.activeRustJobId !== null,
  );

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
    let unlistenPageComposeFinished: (() => void) | undefined;
    let unlistenConvertProgress: (() => void) | undefined;
    let unlistenConvertFinished: (() => void) | undefined;
    let unlistenDragDrop: (() => void) | undefined;
    let unlistenCloseRequested: (() => void) | undefined;

    async function setupListeners() {
      unlistenCloseRequested = await getCurrentWindow().onCloseRequested(
        async (event) => {
          const pmState = usePageManageStore.getState();
          if (pmState.discardModalOpen) {
            event.preventDefault();
            return;
          }
          if (pmState.hasUnsavedChanges) {
            const shouldDiscard = await pmState.requestDiscardConfirmation();
            if (!shouldDiscard) {
              event.preventDefault();
            }
          }
        },
      );
      unlistenProgress = await listen<CompressionProgressEvent>(
        "compression-progress",
        (event) => useCompressStore.getState().handleProgressEvent(event.payload),
      );

      unlistenFinished = await listen<BatchFinishedEvent>(
        "compression-batch-finished",
        (event) => useCompressStore.getState().handleBatchFinished(event.payload),
      );

      unlistenMergeFinished = await listen<MergeFinishedEvent>(
        "merge-finished",
        (event) => useMergeStore.getState().handleMergeFinished(event.payload),
      );

      unlistenSplitProgress = await listen<SplitProgressEvent>(
        "split-progress",
        (event) => useSplitStore.getState().handleSplitProgress(event.payload),
      );

      unlistenSplitFinished = await listen<SplitFinishedEvent>(
        "split-finished",
        (event) => useSplitStore.getState().handleSplitFinished(event.payload),
      );

      unlistenPageComposeFinished = await listen<PageComposeFinishedEvent>(
        "page-compose-finished",
        (event) => usePageManageStore.getState().handleSaveFinished(event.payload),
      );

      unlistenConvertProgress = await listen<ImagesToPdfProgressEvent>(
        "convert-images-progress",
        (event) => useConvertStore.getState().handleImagesProgress(event.payload),
      );

      unlistenConvertFinished = await listen<ImagesToPdfFinishedEvent>(
        "convert-images-finished",
        (event) => useConvertStore.getState().handleImagesFinished(event.payload),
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

          const currentPage = useAppStore.getState().page;
          if (currentPage === "merge") {
            const mergeState = useMergeStore.getState();
            if (!mergeState.activeMergeJobId) {
              void mergeState.addMergePaths(droppedPaths);
            }
          } else if (currentPage === "split") {
            const splitState = useSplitStore.getState();
            if (!splitState.activeSplitJobId) {
              void splitState.setSplitPath(droppedPaths[0]);
            }
          } else if (currentPage === "pages") {
            const pmState = usePageManageStore.getState();
            if (!pmState.activeJobId) {
              if (!pmState.primaryDoc) {
                void pmState.openPrimaryPdf(droppedPaths[0]);
              } else {
                void pmState.prepareInsertPdf(droppedPaths[0]);
              }
            }
          } else if (currentPage === "convert") {
            const cvState = useConvertStore.getState();
            if (!cvState.isRunningLocal && !cvState.activeRustJobId) {
              const hasImages = droppedPaths.some((p) => /\.(png|jpe?g)$/i.test(p));
              if (cvState.tab === "imagesToPdf" || (hasImages && !droppedPaths[0].toLowerCase().endsWith(".pdf"))) {
                if (cvState.tab !== "imagesToPdf") {
                  cvState.setTab("imagesToPdf");
                }
                void cvState.addImagePaths(droppedPaths);
              } else {
                void cvState.openPdfSource(droppedPaths[0]);
              }
            }
          } else {
            // Home or Compress: if images are dropped on Home, route straight to PNG/JPG -> PDF!
            const allImages = droppedPaths.every((p) => /\.(png|jpe?g)$/i.test(p));
            if (currentPage === "home" && allImages) {
              const cvState = useConvertStore.getState();
              if (!cvState.isRunningLocal && !cvState.activeRustJobId) {
                cvState.setTab("imagesToPdf");
                void cvState.addImagePaths(droppedPaths).then(() => {
                  setPage("convert");
                });
              }
            } else {
              const compressState = useCompressStore.getState();
              if (!compressState.activeBatchId) {
                void compressState.addPdfPaths(droppedPaths).then(() => {
                  if (useAppStore.getState().page === "home") {
                    setPage("compress");
                  }
                });
              }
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
      unlistenPageComposeFinished?.();
      unlistenConvertProgress?.();
      unlistenConvertFinished?.();
      unlistenDragDrop?.();
      unlistenCloseRequested?.();
    };
  }, [setPage]);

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
          <button
            type="button"
            className={`nav-item ${page === "pages" ? "active" : ""}`}
            onClick={() => setPage("pages")}
          >
            <span>頁面管理</span>
            {activePagesJobId ? (
              <span className="nav-tag">處理中</span>
            ) : hasUnsavedPageEdits ? (
              <span className="nav-tag">未儲存</span>
            ) : null}
          </button>
          <button
            type="button"
            className={`nav-item ${page === "convert" ? "active" : ""}`}
            onClick={() => setPage("convert")}
          >
            <span>PDF 轉換</span>
            {convertBusy && <span className="nav-tag">處理中</span>}
          </button>
        </nav>

        <div className="nav-group" aria-label="規劃中功能">
          <div className="nav-section-label">後續版本</div>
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
        {page === "pages" && <PageManagePage isDragging={isDragging} />}
        {page === "convert" && <ConvertPage isDragging={isDragging} />}
        {page === "settings" && <SettingsPage />}
      </main>
      <UnsavedChangesModal />
    </div>
  );
}
