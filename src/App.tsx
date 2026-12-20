import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import UnsavedChangesModal from "./components/UnsavedChangesModal";
import UpdateModal from "./components/UpdateModal";
import { useAppStore } from "./store/useAppStore";
import { useCompressStore } from "./store/useCompressStore";
import { useConvertStore } from "./store/useConvertStore";
import { useEditorStore } from "./store/useEditorStore";
import { useMergeStore } from "./store/useMergeStore";
import { useSecurityStore } from "./store/useSecurityStore";
import { useSplitStore } from "./store/useSplitStore";
import HomePage from "./pages/HomePage";
import EditorPage from "./pages/EditorPage";
import CompressPage from "./pages/CompressPage";
import MergePage from "./pages/MergePage";
import SplitPage from "./pages/SplitPage";
import ConvertPage from "./pages/ConvertPage";
import SecurityPage from "./pages/SecurityPage";
import SettingsPage from "./pages/SettingsPage";
import type {
  BatchFinishedEvent,
  CompressionProgressEvent,
  ImagesToPdfFinishedEvent,
  ImagesToPdfProgressEvent,
  MergeFinishedEvent,
  OfficeConvertBatchFinishedEvent,
  OfficeConvertProgressEvent,
  SecurityFinishedEvent,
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
  const convertBusy = useConvertStore(
    (s) => s.isRunningLocal || s.activeRustJobId !== null || s.activeOfficeBatchId !== null,
  );

  const securityBusy = useSecurityStore((s) => s.activeJobId !== null || s.saving);
  const securityDirty = useSecurityStore((s) => s.hasUnsavedChanges);
  const editorBusy = useEditorStore((s) => s.saving || s.loadingDoc);
  const editorDirty = useEditorStore((s) => s.hasUnsavedChanges);

  const [isDragging, setIsDragging] = useState(false);

  useEffect(() => {
    void refreshHealth();
  }, [refreshHealth]);

  useEffect(() => {
    let disposed = false;
    const unlisteners: Array<() => void> = [];

    function trackUnlisten(fn: () => void) {
      if (disposed) {
        fn();
      } else {
        unlisteners.push(fn);
      }
    }

    async function setupListeners() {
      trackUnlisten(
        await getCurrentWindow().onCloseRequested(async (event) => {
          const secState = useSecurityStore.getState();
          if (secState.discardModalOpen) {
            event.preventDefault();
            return;
          }
          if (secState.hasUnsavedChanges) {
            const shouldDiscard = await secState.requestDiscardConfirmation();
            if (!shouldDiscard) {
              event.preventDefault();
              return;
            }
          }
          const edState = useEditorStore.getState();
          if (edState.discardModalOpen) {
            event.preventDefault();
            return;
          }
          if (edState.hasUnsavedChanges) {
            const shouldDiscard = await edState.requestDiscardConfirmation();
            if (!shouldDiscard) {
              event.preventDefault();
            }
          }
        }),
      );
      if (disposed) return;

      trackUnlisten(
        await listen<CompressionProgressEvent>("compression-progress", (event) =>
          useCompressStore.getState().handleProgressEvent(event.payload),
        ),
      );
      if (disposed) return;

      trackUnlisten(
        await listen<BatchFinishedEvent>("compression-batch-finished", (event) =>
          useCompressStore.getState().handleBatchFinished(event.payload),
        ),
      );
      if (disposed) return;

      trackUnlisten(
        await listen<MergeFinishedEvent>("merge-finished", (event) =>
          useMergeStore.getState().handleMergeFinished(event.payload),
        ),
      );
      if (disposed) return;

      trackUnlisten(
        await listen<SplitProgressEvent>("split-progress", (event) =>
          useSplitStore.getState().handleSplitProgress(event.payload),
        ),
      );
      if (disposed) return;

      trackUnlisten(
        await listen<SplitFinishedEvent>("split-finished", (event) =>
          useSplitStore.getState().handleSplitFinished(event.payload),
        ),
      );
      if (disposed) return;

      trackUnlisten(
        await listen<ImagesToPdfProgressEvent>("convert-images-progress", (event) =>
          useConvertStore.getState().handleImagesProgress(event.payload),
        ),
      );
      if (disposed) return;

      trackUnlisten(
        await listen<ImagesToPdfFinishedEvent>("convert-images-finished", (event) =>
          useConvertStore.getState().handleImagesFinished(event.payload),
        ),
      );
      if (disposed) return;

      trackUnlisten(
        await listen<OfficeConvertProgressEvent>("office-convert-progress", (event) =>
          useConvertStore.getState().handleOfficeProgress(event.payload),
        ),
      );
      if (disposed) return;

      trackUnlisten(
        await listen<OfficeConvertBatchFinishedEvent>("office-convert-batch-finished", (event) =>
          useConvertStore.getState().handleOfficeBatchFinished(event.payload),
        ),
      );
      if (disposed) return;

      trackUnlisten(
        await listen<SecurityFinishedEvent>("security-finished", (event) =>
          useSecurityStore.getState().handleFinished(event.payload),
        ),
      );
      if (disposed) return;

      trackUnlisten(
        await getCurrentWebview().onDragDropEvent((event) => {
          if (event.payload.type === "over" || event.payload.type === "enter") {
            setIsDragging(true);
          } else if (event.payload.type === "drop") {
            setIsDragging(false);
            const droppedPaths = event.payload.paths;
            if (droppedPaths.length === 0) return;

            const currentPage = useAppStore.getState().page;
            if (currentPage === "editor") {
              const edState = useEditorStore.getState();
              if (!edState.saving && !edState.loadingDoc) {
                const imgPaths = droppedPaths.filter((p) => /\.(png|jpe?g)$/i.test(p));
                const pdfPaths = droppedPaths.filter((p) => /\.pdf$/i.test(p));
                if (edState.docInfo && imgPaths.length > 0) {
                  void (async () => {
                    for (let i = 0; i < imgPaths.length; i += 1) {
                      await useEditorStore.getState().addImageFromPath(imgPaths[i], undefined, i * 16);
                    }
                  })();
                } else if (pdfPaths.length > 0) {
                  void edState.openPdfPath(pdfPaths[0]);
                } else if (!edState.docInfo) {
                  void edState.openPdfPath(droppedPaths[0]);
                }
              }
            } else if (currentPage === "merge") {
              const mergeState = useMergeStore.getState();
              if (!mergeState.activeMergeJobId) {
                void mergeState.addMergePaths(droppedPaths);
              }
            } else if (currentPage === "split") {
              const splitState = useSplitStore.getState();
              if (!splitState.activeSplitJobId) {
                void splitState.setSplitPath(droppedPaths[0]);
              }
            } else if (currentPage === "security") {
              const secState = useSecurityStore.getState();
              if (!secState.activeJobId && !secState.saving) {
                void secState.openFile(droppedPaths[0]);
              }
            } else if (currentPage === "convert") {
              const cvState = useConvertStore.getState();
              if (!cvState.isRunningLocal && !cvState.activeRustJobId && !cvState.activeOfficeBatchId) {
                const hasOffice = droppedPaths.some((p) => /\.(docx?|pptx?)$/i.test(p));
                const hasImages = droppedPaths.some((p) => /\.(png|jpe?g)$/i.test(p));
                if (cvState.tab === "officeToPdf" || (hasOffice && !droppedPaths[0].toLowerCase().endsWith(".pdf"))) {
                  if (cvState.tab !== "officeToPdf") {
                    cvState.setTab("officeToPdf");
                  }
                  void cvState.addOfficePaths(droppedPaths);
                } else if (
                  cvState.tab === "imagesToPdf" ||
                  (hasImages && !droppedPaths[0].toLowerCase().endsWith(".pdf"))
                ) {
                  if (cvState.tab !== "imagesToPdf") {
                    cvState.setTab("imagesToPdf");
                  }
                  void cvState.addImagePaths(droppedPaths);
                } else {
                  void cvState.openPdfSource(droppedPaths[0]);
                }
              }
            } else {
              // Home or Compress: route images or Office docs directly to the matching converter tab.
              const allImages = droppedPaths.every((p) => /\.(png|jpe?g)$/i.test(p));
              const allOffice = droppedPaths.every((p) => /\.(docx?|pptx?)$/i.test(p));
              if (currentPage === "home" && allOffice) {
                const cvState = useConvertStore.getState();
                if (!cvState.isRunningLocal && !cvState.activeRustJobId && !cvState.activeOfficeBatchId) {
                  cvState.setTab("officeToPdf");
                  void cvState.addOfficePaths(droppedPaths).then(() => {
                    setPage("convert");
                  });
                }
              } else if (currentPage === "home" && allImages) {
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
          } else {
            // "leave" or "cancel"
            setIsDragging(false);
          }
        }),
      );
    }

    void setupListeners();

    return () => {
      disposed = true;
      for (const fn of unlisteners.splice(0)) {
        fn();
      }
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
            className={`nav-item ${page === "convert" ? "active" : ""}`}
            onClick={() => setPage("convert")}
          >
            <span>PDF 轉換</span>
            {convertBusy && <span className="nav-tag">處理中</span>}
          </button>
          <button
            type="button"
            className={`nav-item ${page === "security" ? "active" : ""}`}
            onClick={() => setPage("security")}
          >
            <span>PDF 安全</span>
            {securityBusy ? (
              <span className="nav-tag">處理中</span>
            ) : securityDirty ? (
              <span className="nav-tag">未儲存</span>
            ) : null}
          </button>
          <button
            type="button"
            className={`nav-item ${page === "editor" ? "active" : ""}`}
            onClick={() => setPage("editor")}
          >
            <span>PDF 編輯器</span>
            {editorBusy ? (
              <span className="nav-tag">處理中</span>
            ) : editorDirty ? (
              <span className="nav-tag">未儲存</span>
            ) : null}
          </button>
        </nav>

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
        {page === "editor" && <EditorPage isDragging={isDragging} />}
        {page === "compress" && <CompressPage isDragging={isDragging} />}
        {page === "merge" && <MergePage isDragging={isDragging} />}
        {page === "split" && <SplitPage isDragging={isDragging} />}
        {page === "convert" && <ConvertPage isDragging={isDragging} />}
        {page === "security" && <SecurityPage isDragging={isDragging} />}
        {page === "settings" && <SettingsPage />}
      </main>
      <UnsavedChangesModal />
      <UpdateModal />
    </div>
  );
}
