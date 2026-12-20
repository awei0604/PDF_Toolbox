import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { invoke } from "@tauri-apps/api/core";
import UploadDropzone from "../components/UploadDropzone";
import { useAppStore } from "../store/useAppStore";
import { useCompressStore } from "../store/useCompressStore";
import { formatBytes, formatShortTime } from "../utils/format";

interface HomePageProps {
  isDragging: boolean;
}

export default function HomePage({ isDragging }: HomePageProps) {
  const setPage = useAppStore((s) => s.setPage);
  const addPdfPaths = useCompressStore((s) => s.addPdfPaths);
  const recentTasks = useAppStore((s) => s.recentTasks);
  const clearRecentTasks = useAppStore((s) => s.clearRecentTasks);
  const [revealError, setRevealError] = useState<string | null>(null);

  async function handleQuickSelect() {
    const selected = await open({
      multiple: true,
      filters: [{ name: "PDF 文件", extensions: ["pdf"] }],
    });
    if (!selected) return;
    const paths = Array.isArray(selected) ? selected : [selected];
    if (paths.length > 0) {
      await addPdfPaths(paths);
      setPage("compress");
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
          <h1 className="page-title">首頁</h1>
          <p className="page-desc">選擇功能或直接拖放 PDF 檔案。</p>
        </div>
      </header>

      <div className="page-body">
        <section className="section">
          <UploadDropzone
            title="點擊或拖放 PDF 檔案至此開始壓縮"
            hint="支援單一或多個 PDF 檔案"
            isDragging={isDragging}
            onSelect={() => void handleQuickSelect()}
          />
        </section>

        <section className="section">
          <div className="section-header">
            <h2 className="section-title">功能入口</h2>
          </div>
          <div className="mode-grid">
            <button className="mode-option" onClick={() => setPage("compress")}>
              <div className="mode-option-title">PDF 壓縮</div>
              <div className="mode-option-desc">結構最佳化或縮減檔案容量，支援批次處理。</div>
            </button>
            <button className="mode-option" onClick={() => setPage("merge")}>
              <div className="mode-option-title">PDF 合併</div>
              <div className="mode-option-desc">選取多份 PDF，調整順序後合併成單一檔案。</div>
            </button>
            <button className="mode-option" onClick={() => setPage("split")}>
              <div className="mode-option-title">PDF 分割</div>
              <div className="mode-option-desc">依單頁、頁碼範圍、固定頁數分割或擷取頁面。</div>
            </button>
            <button className="mode-option" onClick={() => setPage("editor")}>
              <div className="mode-option-title">PDF 編輯器</div>
              <div className="mode-option-desc">編輯文字、圖片、圖形與註解，並整合縮圖頁面排序、旋轉、增刪與插入。</div>
            </button>
            <button className="mode-option" onClick={() => setPage("convert")}>
              <div className="mode-option-title">PDF 轉換</div>
              <div className="mode-option-desc">PDF 與圖片互轉、擷取文字，或將 Word / PowerPoint 轉為 PDF。</div>
            </button>
            <button className="mode-option" onClick={() => setPage("security")}>
              <div className="mode-option-title">PDF 安全</div>
              <div className="mode-option-desc">檢視文件資訊，新增或移除開啟密碼並設定使用權限。</div>
            </button>
          </div>
        </section>

        {recentTasks.length > 0 && (
          <section className="section">
            <div className="section-header">
              <h2 className="section-title">最近任務</h2>
              <button className="btn btn-sm" onClick={clearRecentTasks}>
                清除紀錄
              </button>
            </div>
            {revealError && <div className="notice notice-err">{revealError}</div>}
            <div className="file-list">
              {recentTasks.map((task) => (
                <div key={task.id} className="file-row">
                  <div className="file-info">
                    <div className="file-name" title={task.fileName}>
                      {task.fileName}
                    </div>
                    <div className="file-sub" title={task.outputPath}>
                      {formatShortTime(task.timestamp)} · {task.outputPath}
                    </div>
                  </div>
                  <div className="file-metrics">
                    {task.detail
                      ? task.detail
                      : task.originalBytes !== undefined && task.outputBytes !== undefined
                        ? `${formatBytes(task.originalBytes)} → ${formatBytes(task.outputBytes)}`
                        : ""}
                  </div>
                  <span
                    className={`badge ${
                      task.tool === "compress"
                        ? task.reduced
                          ? "badge-ok"
                          : "badge-neutral"
                        : "badge-ok"
                    }`}
                  >
                    {task.tool === "compress"
                      ? task.reduced
                        ? "已縮小"
                        : "未縮小"
                      : "完成"}
                  </span>
                  <button
                    className="btn btn-sm"
                    onClick={() => void handleReveal(task.outputPath)}
                  >
                    開啟資料夾
                  </button>
                </div>
              ))}
            </div>
          </section>
        )}
      </div>
    </>
  );
}
