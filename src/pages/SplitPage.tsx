import { useMemo, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { invoke } from "@tauri-apps/api/core";
import UploadDropzone from "../components/UploadDropzone";
import { useAppStore } from "../store/useAppStore";
import { useSplitStore } from "../store/useSplitStore";
import type { SplitModeKey } from "../types";
import { formatBytes } from "../utils/format";
import { validateSplitInput } from "../utils/pageRange";

interface SplitPageProps {
  isDragging: boolean;
}

export default function SplitPage({ isDragging }: SplitPageProps) {
  const defaultOutputDir = useAppStore((s) => s.defaultOutputDir);
  const splitFile = useSplitStore((s) => s.splitFile);
  const inspectingSplit = useSplitStore((s) => s.inspectingSplit);
  const splitMode = useSplitStore((s) => s.splitMode);
  const splitRangeSpec = useSplitStore((s) => s.splitRangeSpec);
  const splitExtractSpec = useSplitStore((s) => s.splitExtractSpec);
  const splitEveryN = useSplitStore((s) => s.splitEveryN);
  const splitOutputDir = useSplitStore((s) => s.splitOutputDir);
  const activeSplitJobId = useSplitStore((s) => s.activeSplitJobId);
  const splitProgress = useSplitStore((s) => s.splitProgress);
  const splitOutputs = useSplitStore((s) => s.splitOutputs);
  const splitCancelled = useSplitStore((s) => s.splitCancelled);
  const splitError = useSplitStore((s) => s.splitError);

  const setSplitPath = useSplitStore((s) => s.setSplitPath);
  const clearSplitFile = useSplitStore((s) => s.clearSplitFile);
  const setSplitMode = useSplitStore((s) => s.setSplitMode);
  const setSplitRangeSpec = useSplitStore((s) => s.setSplitRangeSpec);
  const setSplitExtractSpec = useSplitStore((s) => s.setSplitExtractSpec);
  const setSplitEveryN = useSplitStore((s) => s.setSplitEveryN);
  const setSplitOutputDir = useSplitStore((s) => s.setSplitOutputDir);
  const startSplit = useSplitStore((s) => s.startSplit);
  const cancelSplit = useSplitStore((s) => s.cancelSplit);

  const [revealError, setRevealError] = useState<string | null>(null);

  const isRunning = activeSplitJobId !== null;
  const totalPages = splitFile?.pageCount ?? 0;
  const hasValidFile = Boolean(splitFile && !splitFile.error && totalPages > 0);

  const validation = useMemo(() => {
    if (!hasValidFile) return null;
    return validateSplitInput(
      splitMode,
      totalPages,
      splitRangeSpec,
      splitExtractSpec,
      splitEveryN,
    );
  }, [hasValidFile, splitMode, totalPages, splitRangeSpec, splitExtractSpec, splitEveryN]);

  const showInlineSpecError =
    validation !== null &&
    !validation.valid &&
    ((splitMode === "ranges" && splitRangeSpec.trim().length > 0) ||
      (splitMode === "extractPages" && splitExtractSpec.trim().length > 0) ||
      splitMode === "everyNPages");

  const canStart = Boolean(!isRunning && hasValidFile && validation?.valid);

  async function handleSelectFile() {
    const selected = await open({
      multiple: false,
      filters: [{ name: "PDF 文件", extensions: ["pdf"] }],
    });
    if (typeof selected === "string") {
      await setSplitPath(selected);
    }
  }

  async function handleSelectOutputDir() {
    const selected = await open({ directory: true, multiple: false });
    if (typeof selected === "string") {
      setSplitOutputDir(selected);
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

  const modeOptions: Array<{ key: SplitModeKey; title: string; desc: string }> = [
    {
      key: "eachPage",
      title: "每頁獨立輸出",
      desc: "將每一頁分別存成獨立的 PDF 檔案。",
    },
    {
      key: "ranges",
      title: "指定頁碼範圍",
      desc: "依輸入的多組頁碼範圍，分別輸出多個 PDF。",
    },
    {
      key: "everyNPages",
      title: "每隔 N 頁分割",
      desc: "按固定頁數切分為多個 PDF 檔案。",
    },
    {
      key: "extractPages",
      title: "擷取指定頁面",
      desc: "抽出指定頁碼或範圍，合併成單一 PDF。",
    },
  ];

  return (
    <>
      <header className="page-header">
        <div>
          <h1 className="page-title">PDF 分割</h1>
          <p className="page-desc">選擇單一 PDF，設定分割方式或頁碼範圍後輸出。</p>
        </div>
        {splitFile && (
          <div className="btn-group">
            <button
              className="btn"
              onClick={() => void handleSelectFile()}
              disabled={isRunning || inspectingSplit}
            >
              {inspectingSplit ? "讀取中..." : "更換檔案"}
            </button>
            <button className="btn" onClick={clearSplitFile} disabled={isRunning}>
              移除
            </button>
          </div>
        )}
      </header>

      <div className="page-body">
        {!splitFile ? (
          <section className="section">
            <UploadDropzone
              title="點擊或拖放單一 PDF 檔案至此"
              hint="選擇要進行分割或擷取頁面的文件"
              isDragging={isDragging}
              loading={inspectingSplit}
              onSelect={() => void handleSelectFile()}
            />
          </section>
        ) : (
          <section className="section">
            <div className="section-header">
              <h2 className="section-title">來源文件</h2>
              {isDragging && <span className="badge badge-active">放開即可更換 PDF</span>}
            </div>
            <div className="file-list">
              <div className="file-row">
                <div className="file-info">
                  <div className="file-name" title={splitFile.name}>
                    {splitFile.name}
                  </div>
                  <div className="file-sub" title={splitFile.path}>
                    {formatBytes(splitFile.sizeBytes)}
                    {splitFile.pageCount !== null ? ` · 共 ${splitFile.pageCount} 頁` : ""}
                  </div>
                  {splitFile.error && <div className="file-error">{splitFile.error}</div>}
                </div>
                <div />
                <span className={`badge ${splitFile.error ? "badge-err" : "badge-neutral"}`}>
                  {splitFile.error ? "無法處理" : "就緒"}
                </span>
                <button className="btn btn-sm" onClick={clearSplitFile} disabled={isRunning}>
                  移除
                </button>
              </div>
            </div>
          </section>
        )}

        <section className="section">
          <div className="section-header">
            <h2 className="section-title">分割方式</h2>
          </div>

          <div className="mode-grid">
            {modeOptions.map((opt) => (
              <button
                key={opt.key}
                type="button"
                className={`mode-option ${splitMode === opt.key ? "selected" : ""}`}
                disabled={isRunning}
                onClick={() => setSplitMode(opt.key)}
              >
                <div className="mode-option-title">{opt.title}</div>
                <div className="mode-option-desc">{opt.desc}</div>
              </button>
            ))}
          </div>

          {splitMode === "ranges" && (
            <div className="inline-fields">
              <label className="field-label">
                頁碼範圍
                <input
                  type="text"
                  className="input-text"
                  placeholder="例如 1-3, 4-6, 7"
                  value={splitRangeSpec}
                  disabled={isRunning}
                  onChange={(e) => setSplitRangeSpec(e.target.value)}
                />
              </label>
              <span className="meta-text">以逗號分隔，每組範圍各自輸出一個 PDF。</span>
            </div>
          )}

          {splitMode === "everyNPages" && (
            <div className="inline-fields">
              <label className="field-label">
                每份頁數
                <input
                  type="number"
                  className="input-number"
                  min={1}
                  max={Math.max(1, totalPages || 9999)}
                  value={splitEveryN === 0 ? "" : splitEveryN}
                  disabled={isRunning}
                  onChange={(e) => {
                    const raw = e.target.value.trim();
                    setSplitEveryN(raw === "" ? 0 : Number.parseInt(raw, 10) || 0);
                  }}
                />
              </label>
            </div>
          )}

          {splitMode === "extractPages" && (
            <div className="inline-fields">
              <label className="field-label">
                擷取頁碼
                <input
                  type="text"
                  className="input-text"
                  placeholder="例如 1, 3, 5-8"
                  value={splitExtractSpec}
                  disabled={isRunning}
                  onChange={(e) => setSplitExtractSpec(e.target.value)}
                />
              </label>
              <span className="meta-text">將指定頁面依序合併輸出為單一 PDF。</span>
            </div>
          )}

          {showInlineSpecError && validation?.error && (
            <div className="notice notice-err">{validation.error}</div>
          )}
        </section>

        <section className="section">
          <div className="section-header">
            <h2 className="section-title">輸出位置</h2>
          </div>
          <div className="path-bar">
            <span
              className="path-text"
              title={splitOutputDir ?? defaultOutputDir ?? "與來源檔案相同資料夾"}
            >
              {splitOutputDir ?? defaultOutputDir ?? "與來源檔案相同資料夾"}
            </span>
            <div className="btn-group">
              <button
                className="btn btn-sm"
                onClick={() => void handleSelectOutputDir()}
                disabled={isRunning}
              >
                變更資料夾
              </button>
              {splitOutputDir && (
                <button
                  className="btn btn-sm"
                  onClick={() => setSplitOutputDir(null)}
                  disabled={isRunning}
                >
                  恢復預設
                </button>
              )}
            </div>
          </div>
        </section>

        {splitError && <div className="notice notice-err">{splitError}</div>}
        {revealError && <div className="notice notice-err">{revealError}</div>}
        {splitCancelled && <div className="notice notice-warn">已取消分割任務。</div>}

        <div className="action-bar">
          <span className="meta-text">
            {isRunning
              ? splitProgress
                ? `正在處理 · ${splitProgress.completed} / ${splitProgress.total} · ${splitProgress.currentLabel}`
                : "正在分割中"
              : validation?.valid
                ? `預計輸出 ${validation.outputFileCount} 個檔案 · 共 ${validation.totalOutputPages} 頁`
                : "請選擇檔案並確認分割設定"}
          </span>
          <div className="btn-group">
            {isRunning ? (
              <button className="btn btn-danger" onClick={() => void cancelSplit()}>
                取消處理
              </button>
            ) : (
              <button
                className="btn btn-primary"
                disabled={!canStart}
                onClick={() => void startSplit()}
              >
                開始分割
              </button>
            )}
          </div>
        </div>

        {splitOutputs.length > 0 && (
          <section className="section">
            <div className="section-header">
              <h2 className="section-title">
                輸出檔案清單 · 共 {splitOutputs.filter((o) => o.outputPath !== null).length} 個成功
              </h2>
            </div>
            <div className="file-list">
              {splitOutputs.map((out, i) => (
                <div key={`${out.label}-${i}`} className="file-row">
                  <div className="file-info">
                    <div className="file-name" title={out.fileName ?? `頁碼 ${out.label}`}>
                      {out.fileName ?? `頁碼 ${out.label}`}
                    </div>
                    {out.outputPath && (
                      <div className="file-sub" title={out.outputPath}>
                        {out.outputPath}
                      </div>
                    )}
                    {out.error && <div className="file-error">{out.error}</div>}
                  </div>
                  <div className="file-metrics">
                    {out.pageCount !== null ? `${out.pageCount} 頁` : ""}
                    {out.sizeBytes !== null ? ` · ${formatBytes(out.sizeBytes)}` : ""}
                  </div>
                  <span className={`badge ${out.error ? "badge-err" : "badge-ok"}`}>
                    {out.error ? "失敗" : "完成"}
                  </span>
                  <div>
                    {out.outputPath && (
                      <button
                        className="btn btn-sm"
                        onClick={() => void handleReveal(out.outputPath!)}
                      >
                        開啟資料夾
                      </button>
                    )}
                  </div>
                </div>
              ))}
            </div>
          </section>
        )}
      </div>
    </>
  );
}
