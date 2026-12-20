import { useEffect, useMemo, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { invoke } from "@tauri-apps/api/core";
import UploadDropzone from "../components/UploadDropzone";
import { useAppStore } from "../store/useAppStore";
import { useConvertStore } from "../store/useConvertStore";
import type { ImagePdfPageLayout } from "../types";
import { formatBytes } from "../utils/format";
import { expandPageSpecToNumbers } from "../utils/pageRange";

interface ConvertPageProps {
  isDragging: boolean;
}

const DPI_PRESETS = [72, 150, 200, 300];

export default function ConvertPage({ isDragging }: ConvertPageProps) {
  const defaultOutputDir = useAppStore((s) => s.defaultOutputDir);

  const tab = useConvertStore((s) => s.tab);
  const outputDir = useConvertStore((s) => s.outputDir);
  const pdfSource = useConvertStore((s) => s.pdfSource);
  const openingPdf = useConvertStore((s) => s.openingPdf);

  const imageFormat = useConvertStore((s) => s.imageFormat);
  const dpi = useConvertStore((s) => s.dpi);
  const jpgQuality = useConvertStore((s) => s.jpgQuality);
  const pageScope = useConvertStore((s) => s.pageScope);
  const pageRangeSpec = useConvertStore((s) => s.pageRangeSpec);
  const imageOutputs = useConvertStore((s) => s.imageOutputs);

  const txtOutputName = useConvertStore((s) => s.txtOutputName);
  const includePageHeaders = useConvertStore((s) => s.includePageHeaders);
  const txtResult = useConvertStore((s) => s.txtResult);

  const imageItems = useConvertStore((s) => s.imageItems);
  const inspectingImages = useConvertStore((s) => s.inspectingImages);
  const pdfLayout = useConvertStore((s) => s.pdfLayout);
  const pdfMarginPt = useConvertStore((s) => s.pdfMarginPt);
  const pdfOutputName = useConvertStore((s) => s.pdfOutputName);
  const activeRustJobId = useConvertStore((s) => s.activeRustJobId);
  const pdfResult = useConvertStore((s) => s.pdfResult);

  const officeItems = useConvertStore((s) => s.officeItems);
  const officeEngine = useConvertStore((s) => s.officeEngine);
  const checkingOfficeEngine = useConvertStore((s) => s.checkingOfficeEngine);
  const inspectingOffice = useConvertStore((s) => s.inspectingOffice);
  const activeOfficeBatchId = useConvertStore((s) => s.activeOfficeBatchId);
  const officeSummary = useConvertStore((s) => s.officeSummary);

  const isRunningLocal = useConvertStore((s) => s.isRunningLocal);
  const progress = useConvertStore((s) => s.progress);
  const cancelled = useConvertStore((s) => s.cancelled);
  const error = useConvertStore((s) => s.error);

  const setTab = useConvertStore((s) => s.setTab);
  const setOutputDir = useConvertStore((s) => s.setOutputDir);
  const openPdfSource = useConvertStore((s) => s.openPdfSource);
  const clearPdfSource = useConvertStore((s) => s.clearPdfSource);

  const setImageFormat = useConvertStore((s) => s.setImageFormat);
  const setDpi = useConvertStore((s) => s.setDpi);
  const setJpgQuality = useConvertStore((s) => s.setJpgQuality);
  const setPageScope = useConvertStore((s) => s.setPageScope);
  const setPageRangeSpec = useConvertStore((s) => s.setPageRangeSpec);
  const startPdfToImages = useConvertStore((s) => s.startPdfToImages);

  const setTxtOutputName = useConvertStore((s) => s.setTxtOutputName);
  const setIncludePageHeaders = useConvertStore((s) => s.setIncludePageHeaders);
  const startPdfToTxt = useConvertStore((s) => s.startPdfToTxt);

  const addImagePaths = useConvertStore((s) => s.addImagePaths);
  const moveImageItem = useConvertStore((s) => s.moveImageItem);
  const removeImageItem = useConvertStore((s) => s.removeImageItem);
  const clearImageItems = useConvertStore((s) => s.clearImageItems);
  const setPdfLayout = useConvertStore((s) => s.setPdfLayout);
  const setPdfMarginPt = useConvertStore((s) => s.setPdfMarginPt);
  const setPdfOutputName = useConvertStore((s) => s.setPdfOutputName);
  const startImagesToPdf = useConvertStore((s) => s.startImagesToPdf);

  const refreshOfficeEngine = useConvertStore((s) => s.refreshOfficeEngine);
  const addOfficePaths = useConvertStore((s) => s.addOfficePaths);
  const removeOfficeItem = useConvertStore((s) => s.removeOfficeItem);
  const clearOfficeItems = useConvertStore((s) => s.clearOfficeItems);
  const startOfficeToPdfBatch = useConvertStore((s) => s.startOfficeToPdfBatch);

  const cancelActiveConversion = useConvertStore((s) => s.cancelActiveConversion);

  const [revealError, setRevealError] = useState<string | null>(null);
  const [dpiDraft, setDpiDraft] = useState(String(dpi));
  const [qualityDraft, setQualityDraft] = useState(String(jpgQuality));

  useEffect(() => {
    setDpiDraft(String(dpi));
  }, [dpi]);

  useEffect(() => {
    setQualityDraft(String(jpgQuality));
  }, [jpgQuality]);

  function commitDpiDraft() {
    const parsed = Number.parseInt(dpiDraft, 10);
    const clamped = Number.isFinite(parsed)
      ? Math.min(300, Math.max(72, parsed))
      : dpi;
    setDpi(clamped);
    setDpiDraft(String(clamped));
  }

  function commitQualityDraft() {
    const parsed = Number.parseInt(qualityDraft, 10);
    const clamped = Number.isFinite(parsed)
      ? Math.min(100, Math.max(30, parsed))
      : jpgQuality;
    setJpgQuality(clamped);
    setQualityDraft(String(clamped));
  }

  const isRunning = isRunningLocal || activeRustJobId !== null || activeOfficeBatchId !== null;
  const effectiveDirText = outputDir ?? defaultOutputDir ?? "與來源檔案相同資料夾";
  const validOfficeCount = officeItems.filter((i) => i.status !== "invalid").length;

  useEffect(() => {
    if (tab === "officeToPdf" && !officeEngine && !checkingOfficeEngine) {
      void refreshOfficeEngine();
    }
  }, [tab, officeEngine, checkingOfficeEngine, refreshOfficeEngine]);

  const rangeValidation = useMemo(() => {
    if (!pdfSource || pageScope !== "range") return null;
    return expandPageSpecToNumbers(pageRangeSpec, pdfSource.pageCount);
  }, [pdfSource, pageScope, pageRangeSpec]);

  const hasInvalidImages = imageItems.some((i) => i.error !== null);

  async function handleSelectPdf() {
    const selected = await open({
      multiple: false,
      filters: [{ name: "PDF 文件", extensions: ["pdf"] }],
    });
    if (typeof selected === "string") {
      await openPdfSource(selected);
    }
  }

  async function handleSelectImages() {
    const selected = await open({
      multiple: true,
      filters: [{ name: "PNG / JPG 圖片", extensions: ["png", "jpg", "jpeg"] }],
    });
    if (!selected) return;
    const paths = Array.isArray(selected) ? selected : [selected];
    await addImagePaths(paths);
  }

  async function handleSelectOfficeFiles() {
    const selected = await open({
      multiple: true,
      filters: [
        { name: "Word / PowerPoint 文件", extensions: ["doc", "docx", "ppt", "pptx"] },
      ],
    });
    if (!selected) return;
    const paths = Array.isArray(selected) ? selected : [selected];
    await addOfficePaths(paths);
  }

  function officeErrorCategoryLabel(cat: string | null): string {
    switch (cat) {
      case "environment":
        return "環境問題";
      case "engine":
        return "引擎問題";
      case "document":
        return "文件問題";
      case "output":
        return "輸出問題";
      case "cancelled":
        return "已取消";
      default:
        return "錯誤";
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

  const layoutOptions: Array<{ key: ImagePdfPageLayout; title: string; desc: string }> = [
    {
      key: "a4Auto",
      title: "A4 自動方向",
      desc: "依每張圖片寬高自動選擇 A4 直向或橫向。",
    },
    {
      key: "fitImage",
      title: "依圖片原始比例",
      desc: "依每張圖片像素比例建立滿版無邊距頁面。",
    },
    {
      key: "a4Portrait",
      title: "A4 固定直向",
      desc: "統一建立 A4 直向頁面並等比例置中。",
    },
    {
      key: "a4Landscape",
      title: "A4 固定橫向",
      desc: "統一建立 A4 橫向頁面並等比例置中。",
    },
  ];

  const isPdfTab = tab === "pdfToImages" || tab === "pdfToTxt";

  return (
    <>
      <header className="page-header">
        <div>
          <h1 className="page-title">PDF 轉換</h1>
          <p className="page-desc">PDF 與圖片互轉、擷取文字，或將本機 Word / PowerPoint 轉為 PDF。</p>
        </div>

        {isPdfTab && pdfSource && (
          <div className="btn-group">
            <button
              type="button"
              className="btn"
              disabled={isRunning || openingPdf}
              onClick={() => void handleSelectPdf()}
            >
              {openingPdf ? "讀取中..." : "更換檔案"}
            </button>
            <button
              type="button"
              className="btn"
              disabled={isRunning}
              onClick={() => void clearPdfSource()}
            >
              移除
            </button>
          </div>
        )}

        {tab === "imagesToPdf" && imageItems.length > 0 && (
          <div className="btn-group">
            <button
              type="button"
              className="btn"
              disabled={isRunning || inspectingImages}
              onClick={() => void handleSelectImages()}
            >
              {inspectingImages ? "讀取中..." : "加入圖片"}
            </button>
            <button
              type="button"
              className="btn"
              disabled={isRunning}
              onClick={clearImageItems}
            >
              清除清單
            </button>
          </div>
        )}

        {tab === "officeToPdf" && officeItems.length > 0 && (
          <div className="btn-group">
            <button
              type="button"
              className="btn"
              disabled={isRunning || inspectingOffice}
              onClick={() => void handleSelectOfficeFiles()}
            >
              {inspectingOffice ? "讀取中..." : "加入文件"}
            </button>
            <button
              type="button"
              className="btn"
              disabled={isRunning}
              onClick={clearOfficeItems}
            >
              清除清單
            </button>
          </div>
        )}
      </header>

      <div className="page-body">
        <div className="tab-bar" role="tablist" aria-label="轉換模式">
          <button
            type="button"
            role="tab"
            aria-selected={tab === "pdfToImages"}
            className={`tab-btn ${tab === "pdfToImages" ? "active" : ""}`}
            disabled={isRunning}
            onClick={() => setTab("pdfToImages")}
          >
            PDF → PNG / JPG
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "imagesToPdf"}
            className={`tab-btn ${tab === "imagesToPdf" ? "active" : ""}`}
            disabled={isRunning}
            onClick={() => setTab("imagesToPdf")}
          >
            PNG / JPG → PDF
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "pdfToTxt"}
            className={`tab-btn ${tab === "pdfToTxt" ? "active" : ""}`}
            disabled={isRunning}
            onClick={() => setTab("pdfToTxt")}
          >
            PDF → TXT
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "officeToPdf"}
            className={`tab-btn ${tab === "officeToPdf" ? "active" : ""}`}
            disabled={isRunning}
            onClick={() => setTab("officeToPdf")}
          >
            Word / PPT → PDF
          </button>
        </div>

        {/* Office Engine Status Banner */}
        {tab === "officeToPdf" && (
          <section className="section">
            <div className="path-bar">
              <div className="file-info">
                <div className="file-name">
                  本機轉換引擎：LibreOffice{" "}
                  {officeEngine?.version ? `v${officeEngine.version}` : ""}
                </div>
                <div className="file-sub" title={officeEngine?.executablePath ?? undefined}>
                  {checkingOfficeEngine
                    ? "正在偵測本機 LibreOffice 執行檔與版本..."
                    : officeEngine?.available
                      ? `${officeEngine.executablePath ?? ""} · 授權：${officeEngine.license} · 完全本機離線轉換`
                      : officeEngine?.note ??
                        "未偵測到本機 LibreOffice。請安裝 LibreOffice 7.0+ 後再點擊重新檢查。"}
                </div>
              </div>
              <div className="btn-group">
                <span
                  className={`badge ${
                    officeEngine?.available
                      ? "badge-ok"
                      : checkingOfficeEngine
                        ? "badge-neutral"
                        : "badge-warn"
                  }`}
                >
                  {checkingOfficeEngine
                    ? "檢查中"
                    : officeEngine?.available
                      ? "可用"
                      : "未安裝"}
                </span>
                <button
                  type="button"
                  className="btn btn-sm"
                  disabled={checkingOfficeEngine || isRunning}
                  onClick={() => void refreshOfficeEngine()}
                >
                  重新檢查引擎
                </button>
              </div>
            </div>
            <div className="notice notice-warn" style={{ marginTop: 8 }}>
              提醒：轉換完全於本機離線執行，不會上傳文件。若原文件使用系統未安裝之特殊字型、複雜巨集或嵌入式物件，排版結果可能與 Microsoft Office 顯示略有差異。
            </div>
          </section>
        )}

        {/* Source File Section */}
        {tab === "officeToPdf" ? (
          officeItems.length === 0 ? (
            <section className="section">
              <UploadDropzone
                title="點擊或拖放 Word / PowerPoint 檔案至此"
                hint="支援批次選取 .doc、.docx、.ppt、.pptx（不會覆蓋原始檔與同名 PDF）"
                isDragging={isDragging}
                loading={inspectingOffice}
                onSelect={() => void handleSelectOfficeFiles()}
              />
            </section>
          ) : (
            <section className="section">
              <div className="section-header">
                <h2 className="section-title">待轉換文件 · 共 {officeItems.length} 個</h2>
                {isDragging && <span className="badge badge-active">放開即可加入清單</span>}
              </div>
              <div className="file-list">
                {officeItems.map((item) => (
                  <div key={item.id} className="file-row">
                    <div className="file-info">
                      <div className="file-name" title={item.name}>
                        {item.docKind && (
                          <span className="badge badge-neutral" style={{ marginRight: 6 }}>
                            {item.docKind === "powerpoint" ? "PPT" : "Word"}
                          </span>
                        )}
                        {item.name}
                      </div>
                      <div className="file-sub" title={item.outputPath ?? item.path}>
                        {formatBytes(item.sizeBytes)}
                        {item.stage ? ` · ${item.stage}` : ""}
                        {item.status === "success" && item.outputPath
                          ? ` · 輸出：${item.outputPath}`
                          : ""}
                      </div>
                      {item.error && (
                        <div className="file-sub" style={{ color: "#b91c1c" }}>
                          [{officeErrorCategoryLabel(item.errorCategory)}] {item.error}
                          {item.suggestion ? `（建議：${item.suggestion}）` : ""}
                        </div>
                      )}
                    </div>
                    <div className="file-metrics">
                      {item.status === "success" && item.pageCount != null && item.outputBytes != null
                        ? `${item.pageCount} 頁 · ${formatBytes(item.outputBytes)}`
                        : ""}
                    </div>
                    <span
                      className={`badge ${
                        item.status === "success"
                          ? "badge-ok"
                          : item.status === "error" || item.status === "invalid"
                            ? "badge-err"
                            : item.status === "processing"
                              ? "badge-active"
                              : item.status === "cancelled"
                                ? "badge-warn"
                                : "badge-neutral"
                      }`}
                    >
                      {item.status === "success"
                        ? "完成"
                        : item.status === "error"
                          ? "失敗"
                          : item.status === "invalid"
                            ? "無法處理"
                            : item.status === "processing"
                              ? "轉換中"
                              : item.status === "cancelled"
                                ? "已取消"
                                : "就緒"}
                    </span>
                    <div className="btn-group">
                      {item.status === "success" && item.outputPath && (
                        <button
                          type="button"
                          className="btn btn-sm"
                          onClick={() => void handleReveal(item.outputPath!)}
                        >
                          開啟資料夾
                        </button>
                      )}
                      <button
                        type="button"
                        className="btn btn-sm"
                        disabled={isRunning}
                        onClick={() => removeOfficeItem(item.id)}
                      >
                        移除
                      </button>
                    </div>
                  </div>
                ))}
              </div>
              {officeSummary && (
                <div
                  className={`notice ${officeSummary.failed > 0 ? "notice-warn" : "notice-ok"}`}
                  style={{ marginTop: 8 }}
                >
                  批次完成：成功 {officeSummary.succeeded} 個、失敗 {officeSummary.failed} 個
                  {officeSummary.skipped > 0 ? `、取消／略過 ${officeSummary.skipped} 個` : ""}。
                </div>
              )}
            </section>
          )
        ) : isPdfTab ? (
          !pdfSource ? (
            <section className="section">
              <UploadDropzone
                title="點擊或拖放單一 PDF 檔案至此"
                hint={
                  tab === "pdfToImages"
                    ? "將 PDF 頁面渲染匯出為 PNG 或 JPG 圖片"
                    : "擷取 PDF 內嵌文字層並儲存為 TXT 純文字檔"
                }
                isDragging={isDragging}
                loading={openingPdf}
                onSelect={() => void handleSelectPdf()}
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
                    <div className="file-name" title={pdfSource.name}>
                      {pdfSource.name}
                    </div>
                    <div className="file-sub" title={pdfSource.path}>
                      {formatBytes(pdfSource.sizeBytes)} · 共 {pdfSource.pageCount} 頁
                    </div>
                  </div>
                  <div />
                  <span className="badge badge-neutral">就緒</span>
                  <button
                    type="button"
                    className="btn btn-sm"
                    disabled={isRunning}
                    onClick={() => void clearPdfSource()}
                  >
                    移除
                  </button>
                </div>
              </div>
            </section>
          )
        ) : imageItems.length === 0 ? (
          <section className="section">
            <UploadDropzone
              title="點擊或拖放 PNG / JPG 圖片至此"
              hint="支援單張圖片轉 PDF 或多張圖片依序合併為單一 PDF"
              isDragging={isDragging}
              loading={inspectingImages}
              onSelect={() => void handleSelectImages()}
            />
          </section>
        ) : (
          <section className="section">
            <div className="section-header">
              <h2 className="section-title">
                圖片順序 · 共 {imageItems.length} 張
              </h2>
              {isDragging && <span className="badge badge-active">放開即可加入圖片</span>}
            </div>
            <div className="file-list">
              {imageItems.map((img, idx) => (
                <div key={img.id} className="merge-row">
                  <div className="order-index">{idx + 1}</div>
                  <div className="file-info">
                    <div className="file-name" title={img.name}>
                      {img.name}
                    </div>
                    <div className="file-sub" title={img.path}>
                      {formatBytes(img.sizeBytes)}
                      {img.format ? ` · ${img.format}` : ""}
                      {img.widthPx && img.heightPx
                        ? ` · ${img.widthPx} × ${img.heightPx} px`
                        : ""}
                    </div>
                    {img.error && <div className="file-error">{img.error}</div>}
                  </div>
                  <span className={`badge ${img.error ? "badge-err" : "badge-neutral"}`}>
                    {img.error ? "無法讀取" : "就緒"}
                  </span>
                  <div className="btn-group">
                    <button
                      type="button"
                      className="btn btn-sm"
                      disabled={isRunning || idx === 0}
                      onClick={() => moveImageItem(idx, -1)}
                    >
                      上移
                    </button>
                    <button
                      type="button"
                      className="btn btn-sm"
                      disabled={isRunning || idx === imageItems.length - 1}
                      onClick={() => moveImageItem(idx, 1)}
                    >
                      下移
                    </button>
                    <button
                      type="button"
                      className="btn btn-sm"
                      disabled={isRunning}
                      onClick={() => removeImageItem(img.id)}
                    >
                      移除
                    </button>
                  </div>
                </div>
              ))}
            </div>
          </section>
        )}

        {/* Mode-Specific Settings */}
        {tab === "pdfToImages" && (
          <section className="section">
            <div className="section-header">
              <h2 className="section-title">圖片匯出設定</h2>
            </div>

            <div className="notice notice-info">
              此功能會將 PDF 每一頁依指定解析度完整渲染為圖片，而非直接抽取文件內嵌原圖。
            </div>

            <div className="inline-fields">
              <label className="field-label">
                圖片格式
                <select
                  className="input-select"
                  value={imageFormat}
                  disabled={isRunning}
                  onChange={(e) => setImageFormat(e.target.value as "png" | "jpg")}
                >
                  <option value="png">PNG · 無損清晰</option>
                  <option value="jpg">JPG · 檔案較小</option>
                </select>
              </label>

              <label className="field-label">
                解析度 DPI
                <input
                  type="number"
                  className="input-number"
                  min={72}
                  max={300}
                  value={dpiDraft}
                  disabled={isRunning}
                  onChange={(e) => {
                    const raw = e.target.value;
                    setDpiDraft(raw);
                    const parsed = Number.parseInt(raw, 10);
                    if (Number.isFinite(parsed) && parsed >= 72 && parsed <= 300) {
                      setDpi(parsed);
                    }
                  }}
                  onBlur={commitDpiDraft}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") commitDpiDraft();
                  }}
                />
              </label>

              <div className="btn-group">
                {DPI_PRESETS.map((preset) => (
                  <button
                    key={preset}
                    type="button"
                    className={`btn btn-sm ${dpi === preset ? "btn-primary" : ""}`}
                    disabled={isRunning}
                    onClick={() => setDpi(preset)}
                  >
                    {preset} DPI
                  </button>
                ))}
              </div>

              {imageFormat === "jpg" && (
                <label className="field-label">
                  JPG 品質 30–100
                  <input
                    type="number"
                    className="input-number"
                    min={30}
                    max={100}
                    value={qualityDraft}
                    disabled={isRunning}
                    onChange={(e) => {
                      const raw = e.target.value;
                      setQualityDraft(raw);
                      const parsed = Number.parseInt(raw, 10);
                      if (Number.isFinite(parsed) && parsed >= 30 && parsed <= 100) {
                        setJpgQuality(parsed);
                      }
                    }}
                    onBlur={commitQualityDraft}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") commitQualityDraft();
                    }}
                  />
                </label>
              )}
            </div>

            <div className="inline-fields">
              <label className="field-label">
                匯出頁面
                <select
                  className="input-select"
                  value={pageScope}
                  disabled={isRunning}
                  onChange={(e) => setPageScope(e.target.value as "all" | "range")}
                >
                  <option value="all">全部頁面</option>
                  <option value="range">指定頁碼範圍</option>
                </select>
              </label>

              {pageScope === "range" && (
                <label className="field-label">
                  頁碼
                  <input
                    type="text"
                    className="input-text input-compact"
                    placeholder="例如 1-3, 5"
                    value={pageRangeSpec}
                    disabled={isRunning}
                    onChange={(e) => setPageRangeSpec(e.target.value)}
                  />
                </label>
              )}
            </div>

            {pageScope === "range" && rangeValidation?.error && (
              <div className="notice notice-err">{rangeValidation.error}</div>
            )}
          </section>
        )}

        {tab === "imagesToPdf" && (
          <section className="section">
            <div className="section-header">
              <h2 className="section-title">頁面尺寸與排版</h2>
            </div>

            <div className="mode-grid">
              {layoutOptions.map((opt) => (
                <button
                  key={opt.key}
                  type="button"
                  className={`mode-option ${pdfLayout === opt.key ? "selected" : ""}`}
                  disabled={isRunning}
                  onClick={() => setPdfLayout(opt.key)}
                >
                  <div className="mode-option-title">{opt.title}</div>
                  <div className="mode-option-desc">{opt.desc}</div>
                </button>
              ))}
            </div>

            <div className="inline-fields">
              <label className="field-label">
                輸出檔名
                <input
                  type="text"
                  className="input-text input-compact"
                  placeholder={
                    imageItems.length > 0
                      ? `${imageItems[0].name.replace(/\.(png|jpe?g)$/i, "")}.pdf`
                      : "images.pdf"
                  }
                  value={pdfOutputName}
                  disabled={isRunning}
                  onChange={(e) => setPdfOutputName(e.target.value)}
                />
              </label>

              {pdfLayout !== "fitImage" && (
                <label className="field-label">
                  頁面留白
                  <select
                    className="input-select"
                    value={pdfMarginPt}
                    disabled={isRunning}
                    onChange={(e) => setPdfMarginPt(Number(e.target.value))}
                  >
                    <option value={24}>標準留白</option>
                    <option value={0}>無邊距</option>
                  </select>
                </label>
              )}
            </div>
          </section>
        )}

        {tab === "pdfToTxt" && (
          <section className="section">
            <div className="section-header">
              <h2 className="section-title">文字擷取設定與限制</h2>
            </div>

            <div className="notice notice-info">
              僅擷取 PDF 內嵌文字層，無法保證還原多欄或表格排版；純圖片掃描檔不含文字層，需另外使用
              OCR 工具辨識。
            </div>

            <div className="inline-fields">
              <label className="field-label">
                輸出檔名
                <input
                  type="text"
                  className="input-text input-compact"
                  placeholder={
                    pdfSource
                      ? `${pdfSource.name.replace(/\.pdf$/i, "")}.txt`
                      : "extracted.txt"
                  }
                  value={txtOutputName}
                  disabled={isRunning}
                  onChange={(e) => setTxtOutputName(e.target.value)}
                />
              </label>

              <label className="checkbox-label">
                <input
                  type="checkbox"
                  checked={includePageHeaders}
                  disabled={isRunning}
                  onChange={(e) => setIncludePageHeaders(e.target.checked)}
                />
                多頁文件加入頁碼分隔標記
              </label>
            </div>
          </section>
        )}

        {/* Output Folder */}
        <section className="section">
          <div className="section-header">
            <h2 className="section-title">輸出位置</h2>
          </div>
          <div className="path-bar">
            <span className="path-text" title={effectiveDirText}>
              {effectiveDirText}
            </span>
            <div className="btn-group">
              <button
                type="button"
                className="btn btn-sm"
                disabled={isRunning}
                onClick={() => void handleSelectOutputDir()}
              >
                變更資料夾
              </button>
              {outputDir && (
                <button
                  type="button"
                  className="btn btn-sm"
                  disabled={isRunning}
                  onClick={() => setOutputDir(null)}
                >
                  恢復預設
                </button>
              )}
            </div>
          </div>
        </section>

        {error && <div className="notice notice-err">{error}</div>}
        {revealError && <div className="notice notice-err">{revealError}</div>}
        {cancelled && <div className="notice notice-warn">已取消轉換任務。</div>}

        {/* Results */}
        {tab === "imagesToPdf" && pdfResult && (
          <div className="path-bar">
            <div className="file-info">
              <div className="file-name">
                已建立 PDF · 共 {pdfResult.pageCount} 頁 · {formatBytes(pdfResult.sizeBytes)}
              </div>
              <div className="file-sub" title={pdfResult.outputPath}>
                {pdfResult.outputPath}
              </div>
            </div>
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => void handleReveal(pdfResult.outputPath)}
            >
              開啟資料夾
            </button>
          </div>
        )}

        {tab === "pdfToTxt" && txtResult && (
          <div className="path-bar">
            <div className="file-info">
              <div className="file-name">
                已輸出文字檔 · {txtResult.pagesWithText} / {txtResult.totalPages} 頁含文字 · 共{" "}
                {txtResult.charCount} 字元 · {formatBytes(txtResult.file.sizeBytes)}
              </div>
              <div className="file-sub" title={txtResult.file.outputPath}>
                {txtResult.file.outputPath}
              </div>
            </div>
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => void handleReveal(txtResult.file.outputPath)}
            >
              開啟資料夾
            </button>
          </div>
        )}

        {tab === "pdfToImages" && imageOutputs.length > 0 && (
          <section className="section">
            <div className="section-header">
              <h2 className="section-title">
                已匯出圖片 · 共 {imageOutputs.length} 張
              </h2>
            </div>
            <div className="file-list">
              {imageOutputs.map((out) => (
                <div key={out.outputPath} className="file-row">
                  <div className="file-info">
                    <div className="file-name" title={out.fileName}>
                      {out.fileName}
                    </div>
                    <div className="file-sub" title={out.outputPath}>
                      {out.outputPath}
                    </div>
                  </div>
                  <div className="file-metrics">
                    {out.widthPx && out.heightPx
                      ? `${out.widthPx} × ${out.heightPx} px · `
                      : ""}
                    {formatBytes(out.sizeBytes)}
                  </div>
                  <span className="badge badge-ok">完成</span>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => void handleReveal(out.outputPath)}
                  >
                    開啟資料夾
                  </button>
                </div>
              ))}
            </div>
          </section>
        )}

        {/* Action Bar */}
        <div className="action-bar">
          <span className="meta-text">
            {isRunning && progress
              ? `${progress.label} · ${progress.completed} / ${progress.total}`
              : tab === "pdfToImages"
                ? pdfSource
                  ? pageScope === "all"
                    ? `預計匯出 ${pdfSource.pageCount} 張 ${imageFormat.toUpperCase()} 圖片`
                    : rangeValidation && !rangeValidation.error
                      ? `預計匯出 ${rangeValidation.pages.length} 張 ${imageFormat.toUpperCase()} 圖片`
                      : "請確認頁碼範圍"
                  : "請選擇 PDF 檔案"
                : tab === "officeToPdf"
                  ? validOfficeCount > 0
                    ? `預計轉換 ${validOfficeCount} 份 Office 文件為 PDF`
                    : "請選擇 Word (.doc/.docx) 或 PowerPoint (.ppt/.pptx) 檔案"
                  : tab === "imagesToPdf"
                  ? imageItems.length > 0
                    ? `預計將 ${imageItems.length} 張圖片合併為 1 份 PDF`
                    : "請選擇 PNG 或 JPG 圖片"
                  : pdfSource
                    ? `預計擷取 ${pdfSource.pageCount} 頁內嵌文字`
                    : "請選擇 PDF 檔案"}
          </span>

          <div className="btn-group">
            {isRunning ? (
              <button
                type="button"
                className="btn btn-danger"
                onClick={() => void cancelActiveConversion()}
              >
                取消處理
              </button>
            ) : tab === "pdfToImages" ? (
              <button
                type="button"
                className="btn btn-primary"
                disabled={
                  !pdfSource ||
                  (pageScope === "range" && Boolean(rangeValidation?.error))
                }
                onClick={() => void startPdfToImages()}
              >
                匯出 {imageFormat.toUpperCase()}
              </button>
            ) : tab === "imagesToPdf" ? (
              <button
                type="button"
                className="btn btn-primary"
                disabled={imageItems.length === 0 || hasInvalidImages}
                onClick={() => void startImagesToPdf()}
              >
                轉為 PDF
              </button>
            ) : tab === "officeToPdf" ? (
              <button
                type="button"
                className="btn btn-primary"
                disabled={validOfficeCount === 0 || !officeEngine?.available}
                onClick={() => void startOfficeToPdfBatch()}
              >
                開始轉換 PDF
              </button>
            ) : (
              <button
                type="button"
                className="btn btn-primary"
                disabled={!pdfSource}
                onClick={() => void startPdfToTxt()}
              >
                擷取文字
              </button>
            )}
          </div>
        </div>
      </div>
    </>
  );
}
