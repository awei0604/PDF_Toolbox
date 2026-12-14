import { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { invoke } from "@tauri-apps/api/core";
import PageLargePreview from "../components/PageLargePreview";
import PageThumbnailCard from "../components/PageThumbnailCard";
import UploadDropzone from "../components/UploadDropzone";
import { useAppStore } from "../store/useAppStore";
import { usePageManageStore, type InsertPosition } from "../store/usePageManageStore";
import { formatBytes } from "../utils/format";

interface PageManagePageProps {
  isDragging: boolean;
}

export default function PageManagePage({ isDragging }: PageManagePageProps) {
  const defaultOutputDir = useAppStore((s) => s.defaultOutputDir);

  const primaryDoc = usePageManageStore((s) => s.primaryDoc);
  const loadedDocs = usePageManageStore((s) => s.loadedDocs);
  const openingDoc = usePageManageStore((s) => s.openingDoc);
  const pages = usePageManageStore((s) => s.pages);
  const hasUnsavedChanges = usePageManageStore((s) => s.hasUnsavedChanges);
  const undoStack = usePageManageStore((s) => s.undoStack);
  const selectedIndex = usePageManageStore((s) => s.selectedIndex);
  const zoomPercent = usePageManageStore((s) => s.zoomPercent);

  const pendingInsertDoc = usePageManageStore((s) => s.pendingInsertDoc);
  const openingInsertDoc = usePageManageStore((s) => s.openingInsertDoc);
  const insertRangeSpec = usePageManageStore((s) => s.insertRangeSpec);
  const insertPosition = usePageManageStore((s) => s.insertPosition);

  const outputDir = usePageManageStore((s) => s.outputDir);
  const outputName = usePageManageStore((s) => s.outputName);
  const activeJobId = usePageManageStore((s) => s.activeJobId);
  const error = usePageManageStore((s) => s.error);
  const saveResult = usePageManageStore((s) => s.saveResult);

  const openPrimaryPdf = usePageManageStore((s) => s.openPrimaryPdf);
  const closeDocument = usePageManageStore((s) => s.closeDocument);
  const selectPage = usePageManageStore((s) => s.selectPage);
  const setZoomPercent = usePageManageStore((s) => s.setZoomPercent);
  const movePage = usePageManageStore((s) => s.movePage);
  const rotatePage = usePageManageStore((s) => s.rotatePage);
  const duplicatePage = usePageManageStore((s) => s.duplicatePage);
  const deletePage = usePageManageStore((s) => s.deletePage);
  const undo = usePageManageStore((s) => s.undo);
  const resetAllEdits = usePageManageStore((s) => s.resetAllEdits);

  const prepareInsertPdf = usePageManageStore((s) => s.prepareInsertPdf);
  const cancelInsertPdf = usePageManageStore((s) => s.cancelInsertPdf);
  const setInsertRangeSpec = usePageManageStore((s) => s.setInsertRangeSpec);
  const setInsertPosition = usePageManageStore((s) => s.setInsertPosition);
  const confirmInsertPages = usePageManageStore((s) => s.confirmInsertPages);

  const setOutputDir = usePageManageStore((s) => s.setOutputDir);
  const setOutputName = usePageManageStore((s) => s.setOutputName);
  const startSaveNewPdf = usePageManageStore((s) => s.startSaveNewPdf);
  const cancelSaveJob = usePageManageStore((s) => s.cancelSaveJob);
  const requestDiscardConfirmation = usePageManageStore(
    (s) => s.requestDiscardConfirmation,
  );

  const [dragFromIndex, setDragFromIndex] = useState<number | null>(null);
  const [dragOverIndex, setDragOverIndex] = useState<number | null>(null);
  const [revealError, setRevealError] = useState<string | null>(null);

  const isSaving = activeJobId !== null;
  const activePage = pages[selectedIndex] ?? null;

  // Support Ctrl+Z keyboard undo when editing pages.
  useEffect(() => {
    if (!primaryDoc) return;
    function onKeyDown(e: KeyboardEvent) {
      const target = e.target as HTMLElement | null;
      if (target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA")) {
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z" && !e.shiftKey) {
        e.preventDefault();
        usePageManageStore.getState().undo();
      }
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [primaryDoc]);

  async function handleSelectPrimaryFile() {
    if (primaryDoc && hasUnsavedChanges) {
      const discard = await requestDiscardConfirmation();
      if (!discard) return;
    }
    const selected = await open({
      multiple: false,
      filters: [{ name: "PDF 文件", extensions: ["pdf"] }],
    });
    if (typeof selected === "string") {
      await openPrimaryPdf(selected);
    }
  }

  async function handleCloseDocument() {
    if (hasUnsavedChanges) {
      const discard = await requestDiscardConfirmation();
      if (!discard) return;
    }
    await closeDocument();
  }

  async function handleSelectInsertFile() {
    const selected = await open({
      multiple: false,
      filters: [{ name: "PDF 文件", extensions: ["pdf"] }],
    });
    if (typeof selected === "string") {
      await prepareInsertPdf(selected);
    }
  }

  async function handleSelectOutputDir() {
    const selected = await open({ directory: true, multiple: false });
    if (typeof selected === "string") {
      setOutputDir(selected);
    }
  }

  async function handleReveal(path: string) {
    setRevealError(null);
    try {
      await invoke("reveal_in_explorer", { path });
    } catch (err) {
      setRevealError(err instanceof Error ? err.message : String(err));
    }
  }

  const defaultNamePlaceholder = primaryDoc
    ? `${primaryDoc.name.replace(/\.pdf$/i, "")}_edited.pdf`
    : "edited.pdf";

  return (
    <>
      <header className="page-header">
        <div>
          <h1 className="page-title">頁面管理</h1>
          <p className="page-desc">
            {primaryDoc
              ? `${primaryDoc.name} · 目前共 ${pages.length} 頁${hasUnsavedChanges ? " · 尚未儲存變更" : ""}`
              : "檢視頁面縮圖，調整順序、旋轉、增刪或插入頁面後另存新檔。"}
          </p>
        </div>

        {primaryDoc && (
          <div className="btn-group">
            <button
              type="button"
              className="btn"
              disabled={isSaving || undoStack.length === 0}
              onClick={undo}
              title="快捷鍵 Ctrl+Z"
            >
              復原
            </button>
            <button
              type="button"
              className="btn"
              disabled={isSaving || undoStack.length === 0}
              onClick={resetAllEdits}
            >
              重設修改
            </button>
            <button
              type="button"
              className="btn"
              disabled={isSaving || openingInsertDoc}
              onClick={() => void handleSelectInsertFile()}
            >
              {openingInsertDoc ? "讀取中..." : "插入 PDF"}
            </button>
            <button
              type="button"
              className="btn"
              disabled={isSaving || openingDoc}
              onClick={() => void handleSelectPrimaryFile()}
            >
              更換檔案
            </button>
            <button
              type="button"
              className="btn"
              disabled={isSaving}
              onClick={() => void handleCloseDocument()}
            >
              關閉
            </button>
          </div>
        )}
      </header>

      <div className="page-body">
        {!primaryDoc ? (
          <>
            <section className="section">
              <UploadDropzone
                title="點擊或拖放單一 PDF 檔案至此"
                hint="開啟文件以預覽縮圖並進行頁面排序、旋轉、刪除或插入"
                isDragging={isDragging}
                loading={openingDoc}
                onSelect={() => void handleSelectPrimaryFile()}
              />
            </section>
            {error && <div className="notice notice-err">{error}</div>}
          </>
        ) : (
          <>
            {pendingInsertDoc && (
              <div className="inline-fields">
                <span className="setting-title">
                  插入來源：{pendingInsertDoc.name} · 共 {pendingInsertDoc.pageCount} 頁
                </span>
                <label className="field-label">
                  插入頁碼
                  <input
                    type="text"
                    className="input-text input-compact"
                    value={insertRangeSpec}
                    placeholder={`1-${pendingInsertDoc.pageCount}`}
                    onChange={(e) => setInsertRangeSpec(e.target.value)}
                  />
                </label>
                <label className="field-label">
                  插入位置
                  <select
                    className="input-select"
                    value={insertPosition}
                    onChange={(e) => setInsertPosition(e.target.value as InsertPosition)}
                  >
                    <option value="afterSelected">
                      目前選取頁之後 · 第 {selectedIndex + 1} 頁後
                    </option>
                    <option value="start">文件開頭</option>
                    <option value="end">文件結尾</option>
                  </select>
                </label>
                <div className="btn-group">
                  <button
                    type="button"
                    className="btn btn-primary btn-sm"
                    onClick={confirmInsertPages}
                  >
                    確認插入
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => void cancelInsertPdf()}
                  >
                    取消
                  </button>
                </div>
              </div>
            )}

            {error && <div className="notice notice-err">{error}</div>}
            {revealError && <div className="notice notice-err">{revealError}</div>}

            <div className="page-manager-grid">
              <div className="thumb-grid-panel">
                <div className="thumb-grid-header">
                  <span className="section-title">頁面縮圖 · 可拖曳排序</span>
                  {isDragging && (
                    <span className="badge badge-active">放開即可載入插入來源</span>
                  )}
                </div>

                <div className="thumb-grid">
                  {pages.map((item, idx) => {
                    const docMeta =
                      loadedDocs[item.docId] ??
                      (primaryDoc.docId === item.docId ? primaryDoc : null);
                    return (
                      <PageThumbnailCard
                        key={item.id}
                        item={item}
                        index={idx}
                        totalCount={pages.length}
                        docSizeBytes={docMeta?.sizeBytes ?? 0}
                        selected={idx === selectedIndex}
                        disabled={isSaving}
                        isDragTarget={
                          dragFromIndex !== null &&
                          dragOverIndex === idx &&
                          dragFromIndex !== idx
                        }
                        onSelect={() => selectPage(idx)}
                        onMoveLeft={() => movePage(idx, idx - 1)}
                        onMoveRight={() => movePage(idx, idx + 1)}
                        onRotateRight={() => rotatePage(idx, 90)}
                        onDuplicate={() => duplicatePage(idx)}
                        onDelete={() => deletePage(idx)}
                        onDragStart={() => setDragFromIndex(idx)}
                        onDragEnter={() => setDragOverIndex(idx)}
                        onDragEnd={() => {
                          setDragFromIndex(null);
                          setDragOverIndex(null);
                        }}
                        onDrop={() => {
                          if (dragFromIndex !== null && dragFromIndex !== idx) {
                            movePage(dragFromIndex, idx);
                          }
                          setDragFromIndex(null);
                          setDragOverIndex(null);
                        }}
                      />
                    );
                  })}
                </div>
              </div>

              {activePage && (
                <PageLargePreview
                  item={activePage}
                  index={selectedIndex}
                  totalCount={pages.length}
                  docSizeBytes={
                    loadedDocs[activePage.docId]?.sizeBytes ?? primaryDoc.sizeBytes
                  }
                  zoomPercent={zoomPercent}
                  disabled={isSaving}
                  onSelectPage={selectPage}
                  onChangeZoom={setZoomPercent}
                  onRotateLeft={() => rotatePage(selectedIndex, -90)}
                  onRotateRight={() => rotatePage(selectedIndex, 90)}
                  onDuplicate={() => duplicatePage(selectedIndex)}
                  onDelete={() => deletePage(selectedIndex)}
                />
              )}
            </div>

            {saveResult && (
              <div className="path-bar">
                <div className="file-info">
                  <div className="file-name">
                    已儲存新 PDF · 共 {saveResult.pageCount} 頁 ·{" "}
                    {formatBytes(saveResult.sizeBytes)}
                  </div>
                  <div className="file-sub" title={saveResult.outputPath}>
                    {saveResult.outputPath}
                  </div>
                </div>
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() => void handleReveal(saveResult.outputPath)}
                >
                  開啟資料夾
                </button>
              </div>
            )}

            <div className="action-bar">
              <div className="save-bar-controls">
                <label className="field-label">
                  輸出檔名
                  <input
                    type="text"
                    className="input-text input-compact"
                    placeholder={defaultNamePlaceholder}
                    value={outputName}
                    disabled={isSaving}
                    onChange={(e) => setOutputName(e.target.value)}
                  />
                </label>
                <span
                  className="path-text"
                  title={outputDir ?? defaultOutputDir ?? "與來源檔案相同資料夾"}
                >
                  輸出位置：{outputDir ?? defaultOutputDir ?? "與來源檔案相同資料夾"}
                </span>
                <button
                  type="button"
                  className="btn btn-sm"
                  disabled={isSaving}
                  onClick={() => void handleSelectOutputDir()}
                >
                  變更資料夾
                </button>
                {outputDir && (
                  <button
                    type="button"
                    className="btn btn-sm"
                    disabled={isSaving}
                    onClick={() => setOutputDir(null)}
                  >
                    恢復預設
                  </button>
                )}
              </div>

              <div className="btn-group">
                {isSaving ? (
                  <button
                    type="button"
                    className="btn btn-danger"
                    onClick={() => void cancelSaveJob()}
                  >
                    取消處理
                  </button>
                ) : (
                  <button
                    type="button"
                    className="btn btn-primary"
                    disabled={pages.length === 0}
                    onClick={() => void startSaveNewPdf()}
                  >
                    儲存為新 PDF
                  </button>
                )}
              </div>
            </div>
          </>
        )}
      </div>
    </>
  );
}
