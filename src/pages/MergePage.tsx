import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { invoke } from "@tauri-apps/api/core";
import UploadDropzone from "../components/UploadDropzone";
import { useAppStore } from "../store/useAppStore";
import { useMergeStore } from "../store/useMergeStore";
import { formatBytes } from "../utils/format";

interface MergePageProps {
  isDragging: boolean;
}

export default function MergePage({ isDragging }: MergePageProps) {
  const defaultOutputDir = useAppStore((s) => s.defaultOutputDir);
  const mergeFiles = useMergeStore((s) => s.mergeFiles);
  const inspectingMerge = useMergeStore((s) => s.inspectingMerge);
  const mergeOutputDir = useMergeStore((s) => s.mergeOutputDir);
  const mergeOutputName = useMergeStore((s) => s.mergeOutputName);
  const activeMergeJobId = useMergeStore((s) => s.activeMergeJobId);
  const mergeError = useMergeStore((s) => s.mergeError);
  const mergeResult = useMergeStore((s) => s.mergeResult);

  const addMergePaths = useMergeStore((s) => s.addMergePaths);
  const moveMergeFile = useMergeStore((s) => s.moveMergeFile);
  const removeMergeFile = useMergeStore((s) => s.removeMergeFile);
  const clearMergeFiles = useMergeStore((s) => s.clearMergeFiles);
  const setMergeOutputDir = useMergeStore((s) => s.setMergeOutputDir);
  const setMergeOutputName = useMergeStore((s) => s.setMergeOutputName);
  const startMerge = useMergeStore((s) => s.startMerge);
  const cancelMerge = useMergeStore((s) => s.cancelMerge);

  const [revealError, setRevealError] = useState<string | null>(null);

  const isRunning = activeMergeJobId !== null;
  const hasInvalid = mergeFiles.some((f) => f.error !== null);
  const totalPages = mergeFiles.reduce((acc, f) => acc + (f.pageCount ?? 0), 0);
  const canMerge = !isRunning && !hasInvalid && mergeFiles.length >= 2;

  const defaultNamePlaceholder =
    mergeFiles.length > 0
      ? `${mergeFiles[0].name.replace(/\.pdf$/i, "")}_merged.pdf`
      : "merged.pdf";

  async function handleSelectFiles() {
    const selected = await open({
      multiple: true,
      filters: [{ name: "PDF 文件", extensions: ["pdf"] }],
    });
    if (!selected) return;
    const paths = Array.isArray(selected) ? selected : [selected];
    await addMergePaths(paths);
  }

  async function handleSelectOutputDir() {
    const selected = await open({ directory: true, multiple: false });
    if (typeof selected === "string") {
      setMergeOutputDir(selected);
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

  return (
    <>
      <header className="page-header">
        <div>
          <h1 className="page-title">PDF 合併</h1>
          <p className="page-desc">選取多份 PDF，調整順序後合併成單一檔案。</p>
        </div>
        {mergeFiles.length > 0 && (
          <div className="btn-group">
            <button
              className="btn"
              onClick={() => void handleSelectFiles()}
              disabled={isRunning || inspectingMerge}
            >
              {inspectingMerge ? "讀取中..." : "加入檔案"}
            </button>
            <button className="btn" onClick={clearMergeFiles} disabled={isRunning}>
              清除清單
            </button>
          </div>
        )}
      </header>

      <div className="page-body">
        {mergeFiles.length === 0 ? (
          <section className="section">
            <UploadDropzone
              title="點擊或拖放多份 PDF 檔案至此"
              hint="選取 2 份以上 PDF 進行合併"
              isDragging={isDragging}
              loading={inspectingMerge}
              onSelect={() => void handleSelectFiles()}
            />
          </section>
        ) : (
          <section className="section">
            <div className="section-header">
              <h2 className="section-title">
                合併順序 · 共 {mergeFiles.length} 份文件，合計 {totalPages} 頁
              </h2>
              {isDragging && <span className="badge badge-active">放開即可加入 PDF</span>}
            </div>

            <div className="file-list">
              {mergeFiles.map((item, idx) => (
                <div key={item.id} className="merge-row">
                  <div className="order-index">{idx + 1}</div>
                  <div className="file-info">
                    <div className="file-name" title={item.name}>
                      {item.name}
                    </div>
                    <div className="file-sub" title={item.path}>
                      {formatBytes(item.sizeBytes)}
                      {item.pageCount !== null ? ` · ${item.pageCount} 頁` : ""}
                    </div>
                    {item.error && <div className="file-error">{item.error}</div>}
                  </div>

                  <div>
                    {item.error ? (
                      <span className="badge badge-err">無法處理</span>
                    ) : (
                      <span className="badge badge-neutral">就緒</span>
                    )}
                  </div>

                  <div className="btn-group">
                    <button
                      className="btn btn-sm"
                      disabled={isRunning || idx === 0}
                      onClick={() => moveMergeFile(idx, -1)}
                    >
                      上移
                    </button>
                    <button
                      className="btn btn-sm"
                      disabled={isRunning || idx === mergeFiles.length - 1}
                      onClick={() => moveMergeFile(idx, 1)}
                    >
                      下移
                    </button>
                    <button
                      className="btn btn-sm"
                      disabled={isRunning}
                      onClick={() => removeMergeFile(item.id)}
                    >
                      移除
                    </button>
                  </div>
                </div>
              ))}
            </div>
          </section>
        )}

        <section className="section">
          <div className="section-header">
            <h2 className="section-title">輸出設定</h2>
          </div>

          <div className="inline-fields">
            <label className="field-label">
              輸出檔名
              <input
                type="text"
                className="input-text"
                placeholder={defaultNamePlaceholder}
                value={mergeOutputName}
                disabled={isRunning}
                onChange={(e) => setMergeOutputName(e.target.value)}
              />
            </label>
          </div>

          <div className="path-bar">
            <span
              className="path-text"
              title={mergeOutputDir ?? defaultOutputDir ?? "與第一份檔案相同資料夾"}
            >
              {mergeOutputDir ?? defaultOutputDir ?? "與第一份檔案相同資料夾"}
            </span>
            <div className="btn-group">
              <button
                className="btn btn-sm"
                onClick={() => void handleSelectOutputDir()}
                disabled={isRunning}
              >
                變更資料夾
              </button>
              {mergeOutputDir && (
                <button
                  className="btn btn-sm"
                  onClick={() => setMergeOutputDir(null)}
                  disabled={isRunning}
                >
                  恢復預設
                </button>
              )}
            </div>
          </div>
        </section>

        {mergeError && <div className="notice notice-err">{mergeError}</div>}
        {revealError && <div className="notice notice-err">{revealError}</div>}

        {mergeResult && (
          <div className="path-bar">
            <div className="file-info">
              <div className="file-name">
                合併完成 · 共 {mergeResult.pageCount} 頁 · {formatBytes(mergeResult.sizeBytes)}
              </div>
              <div className="file-sub" title={mergeResult.outputPath}>
                {mergeResult.outputPath}
              </div>
            </div>
            <button
              className="btn btn-sm"
              onClick={() => void handleReveal(mergeResult.outputPath)}
            >
              開啟資料夾
            </button>
          </div>
        )}

        <div className="action-bar">
          <span className="meta-text">
            {isRunning
              ? "正在合併中"
              : mergeFiles.length < 2
                ? "請選取至少 2 份 PDF"
                : `預計合併 ${mergeFiles.length} 份文件 · 共 ${totalPages} 頁`}
          </span>
          <div className="btn-group">
            {isRunning ? (
              <button className="btn btn-danger" onClick={() => void cancelMerge()}>
                取消處理
              </button>
            ) : (
              <button
                className="btn btn-primary"
                disabled={!canMerge}
                onClick={() => void startMerge()}
              >
                合併 PDF
              </button>
            )}
          </div>
        </div>
      </div>
    </>
  );
}
