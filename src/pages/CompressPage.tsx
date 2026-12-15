import { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { invoke } from "@tauri-apps/api/core";
import UploadDropzone from "../components/UploadDropzone";
import { useAppStore } from "../store/useAppStore";
import { useCompressStore } from "../store/useCompressStore";
import type { CompressionModeKey, FileJobStatus } from "../types";
import { formatBytes, formatSavedSummary } from "../utils/format";

interface CompressPageProps {
  isDragging: boolean;
}

const STATUS_LABEL: Record<FileJobStatus, string> = {
  ready: "待處理",
  invalid: "無法處理",
  processing: "處理中",
  success: "完成",
  error: "失敗",
  cancelled: "已取消",
};

function badgeClass(status: FileJobStatus): string {
  switch (status) {
    case "processing":
      return "badge-active";
    case "success":
      return "badge-ok";
    case "error":
    case "invalid":
      return "badge-err";
    case "cancelled":
      return "badge-warn";
    default:
      return "badge-neutral";
  }
}

export default function CompressPage({ isDragging }: CompressPageProps) {
  const defaultOutputDir = useAppStore((s) => s.defaultOutputDir);
  const files = useCompressStore((s) => s.files);
  const inspectingFiles = useCompressStore((s) => s.inspectingFiles);
  const mode = useCompressStore((s) => s.mode);
  const customDpi = useCompressStore((s) => s.customDpi);
  const customJpegQuality = useCompressStore((s) => s.customJpegQuality);
  const outputDir = useCompressStore((s) => s.outputDir);
  const activeBatchId = useCompressStore((s) => s.activeBatchId);
  const batchError = useCompressStore((s) => s.batchError);

  const addPdfPaths = useCompressStore((s) => s.addPdfPaths);
  const removeFile = useCompressStore((s) => s.removeFile);
  const clearFiles = useCompressStore((s) => s.clearFiles);
  const setMode = useCompressStore((s) => s.setMode);
  const setCustomDpi = useCompressStore((s) => s.setCustomDpi);
  const setCustomJpegQuality = useCompressStore((s) => s.setCustomJpegQuality);
  const setOutputDir = useCompressStore((s) => s.setOutputDir);
  const startCompression = useCompressStore((s) => s.startCompression);
  const cancelCompression = useCompressStore((s) => s.cancelCompression);

  const [revealError, setRevealError] = useState<string | null>(null);
  const [dpiDraft, setDpiDraft] = useState(String(customDpi));
  const [qualityDraft, setQualityDraft] = useState(String(customJpegQuality));

  useEffect(() => {
    setDpiDraft(String(customDpi));
  }, [customDpi]);

  useEffect(() => {
    setQualityDraft(String(customJpegQuality));
  }, [customJpegQuality]);

  function commitDpiDraft() {
    const parsed = Number.parseInt(dpiDraft, 10);
    const clamped = Number.isFinite(parsed)
      ? Math.min(300, Math.max(50, parsed))
      : customDpi;
    setCustomDpi(clamped);
    setDpiDraft(String(clamped));
  }

  function commitQualityDraft() {
    const parsed = Number.parseInt(qualityDraft, 10);
    const clamped = Number.isFinite(parsed)
      ? Math.min(95, Math.max(30, parsed))
      : customJpegQuality;
    setCustomJpegQuality(clamped);
    setQualityDraft(String(clamped));
  }

  const isRunning = activeBatchId !== null;
  const runnableCount = files.filter((f) => f.status !== "invalid").length;

  async function handleSelectFiles() {
    const selected = await open({
      multiple: true,
      filters: [{ name: "PDF 文件", extensions: ["pdf"] }],
    });
    if (!selected) return;
    const paths = Array.isArray(selected) ? selected : [selected];
    await addPdfPaths(paths);
  }

  async function handleSelectOutputDir() {
    const selected = await open({
      directory: true,
      multiple: false,
    });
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

  const modeOptions: Array<{
    key: CompressionModeKey;
    title: string;
    desc: string;
  }> = [
    {
      key: "structureOnly",
      title: "結構最佳化",
      desc: "由 qpdf 重新壓縮物件串流，完全不降低圖片畫質。",
    },
    {
      key: "light",
      title: "輕度壓縮",
      desc: "150 DPI · 品質 85，優先保留圖片細節。",
    },
    {
      key: "standard",
      title: "標準壓縮",
      desc: "120 DPI · 品質 75，兼顧容量與可讀性。",
    },
    {
      key: "strong",
      title: "強力壓縮",
      desc: "72 DPI · 品質 55，大幅縮小圖片但可能影響畫質。",
    },
    {
      key: "custom",
      title: "自訂參數",
      desc: "自行設定圖片 DPI 與 JPEG 品質。",
    },
  ];

  return (
    <>
      <header className="page-header">
        <div>
          <h1 className="page-title">PDF 壓縮</h1>
          <p className="page-desc">選擇 PDF，設定壓縮方式與輸出位置後開始處理。</p>
        </div>
        {files.length > 0 && (
          <div className="btn-group">
            <button
              className="btn"
              onClick={() => void handleSelectFiles()}
              disabled={isRunning || inspectingFiles}
            >
              {inspectingFiles ? "讀取中..." : "加入檔案"}
            </button>
            <button className="btn" onClick={clearFiles} disabled={isRunning}>
              清除清單
            </button>
          </div>
        )}
      </header>

      <div className="page-body">
        {files.length === 0 ? (
          <section className="section">
            <UploadDropzone
              title="點擊或拖放 PDF 檔案至此"
              hint="支援單一或多個 PDF 檔案"
              isDragging={isDragging}
              loading={inspectingFiles}
              onSelect={() => void handleSelectFiles()}
            />
          </section>
        ) : (
          <section className="section">
            <div className="section-header">
              <h2 className="section-title">
                文件清單 · 共 {files.length} 份，可處理 {runnableCount} 份
              </h2>
              {isDragging && <span className="badge badge-active">放開即可加入 PDF</span>}
            </div>
            <div className="file-list">
              {files.map((item) => (
                <div key={item.id} className="file-row">
                  <div className="file-info">
                    <div className="file-name" title={item.name}>
                      {item.name}
                    </div>
                    <div className="file-sub" title={item.outputPath ?? item.path}>
                      {formatBytes(item.sizeBytes)}
                      {item.pageCount !== null ? ` · ${item.pageCount} 頁` : ""}
                      {item.stage ? ` · ${item.stage}` : ""}
                    </div>
                    {item.error && <div className="file-error">{item.error}</div>}
                    {item.outputPath && (
                      <div className="file-sub" title={item.outputPath}>
                        輸出：{item.outputPath}
                      </div>
                    )}
                  </div>

                  <div className="file-metrics">
                    {item.outputBytes !== null ? (
                      <>
                        <div>輸出 {formatBytes(item.outputBytes)}</div>
                        <div>
                          {formatSavedSummary(item.savedBytes, item.savedPercent, item.reduced)}
                        </div>
                      </>
                    ) : (
                      <span>{formatBytes(item.sizeBytes)}</span>
                    )}
                  </div>

                  <span className={`badge ${badgeClass(item.status)}`}>
                    {STATUS_LABEL[item.status]}
                  </span>

                  <div className="btn-group">
                    {item.outputPath && (
                      <button
                        className="btn btn-sm"
                        onClick={() => void handleReveal(item.outputPath!)}
                      >
                        開啟資料夾
                      </button>
                    )}
                    <button
                      className="btn btn-sm"
                      onClick={() => removeFile(item.id)}
                      disabled={isRunning}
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
            <h2 className="section-title">壓縮模式</h2>
          </div>

          <div className="mode-grid">
            {modeOptions.map((opt) => (
              <button
                key={opt.key}
                type="button"
                className={`mode-option ${mode === opt.key ? "selected" : ""}`}
                disabled={isRunning}
                onClick={() => setMode(opt.key)}
              >
                <div className="mode-option-title">{opt.title}</div>
                <div className="mode-option-desc">{opt.desc}</div>
              </button>
            ))}
          </div>

          {mode === "custom" && (
            <div className="inline-fields">
              <label className="field-label">
                圖片解析度 DPI
                <input
                  type="number"
                  className="input-number"
                  min={50}
                  max={300}
                  value={dpiDraft}
                  disabled={isRunning}
                  onChange={(e) => {
                    const raw = e.target.value;
                    setDpiDraft(raw);
                    const parsed = Number.parseInt(raw, 10);
                    if (Number.isFinite(parsed) && parsed >= 50 && parsed <= 300) {
                      setCustomDpi(parsed);
                    }
                  }}
                  onBlur={commitDpiDraft}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") commitDpiDraft();
                  }}
                />
              </label>
              <label className="field-label">
                JPEG 品質 30–95
                <input
                  type="number"
                  className="input-number"
                  min={30}
                  max={95}
                  value={qualityDraft}
                  disabled={isRunning}
                  onChange={(e) => {
                    const raw = e.target.value;
                    setQualityDraft(raw);
                    const parsed = Number.parseInt(raw, 10);
                    if (Number.isFinite(parsed) && parsed >= 30 && parsed <= 95) {
                      setCustomJpegQuality(parsed);
                    }
                  }}
                  onBlur={commitQualityDraft}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") commitQualityDraft();
                  }}
                />
              </label>
            </div>
          )}
        </section>

        <section className="section">
          <div className="section-header">
            <h2 className="section-title">輸出位置</h2>
          </div>
          <div className="path-bar">
            <span
              className="path-text"
              title={outputDir ?? defaultOutputDir ?? "與來源檔案相同資料夾"}
            >
              {outputDir ?? defaultOutputDir ?? "與來源檔案相同資料夾"}
            </span>
            <div className="btn-group">
              <button
                className="btn btn-sm"
                onClick={() => void handleSelectOutputDir()}
                disabled={isRunning}
              >
                變更資料夾
              </button>
              {outputDir && (
                <button
                  className="btn btn-sm"
                  onClick={() => setOutputDir(null)}
                  disabled={isRunning}
                >
                  恢復預設
                </button>
              )}
            </div>
          </div>
        </section>

        {batchError && <div className="notice notice-err">{batchError}</div>}
        {revealError && <div className="notice notice-err">{revealError}</div>}

        <div className="action-bar">
          <span className="meta-text">
            {isRunning ? "正在處理中" : `共 ${runnableCount} 份可處理`}
          </span>
          <div className="btn-group">
            {isRunning ? (
              <button className="btn btn-danger" onClick={() => void cancelCompression()}>
                取消處理
              </button>
            ) : (
              <button
                className="btn btn-primary"
                disabled={runnableCount === 0}
                onClick={() => void startCompression()}
              >
                開始壓縮
              </button>
            )}
          </div>
        </div>
      </div>
    </>
  );
}
