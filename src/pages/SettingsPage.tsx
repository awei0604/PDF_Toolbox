import { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { invoke } from "@tauri-apps/api/core";
import CustomSelect from "../components/CustomSelect";
import { useAppStore } from "../store/useAppStore";
import { useCompressStore } from "../store/useCompressStore";
import { useConvertStore } from "../store/useConvertStore";
import { useEditorStore } from "../store/useEditorStore";
import { useMergeStore } from "../store/useMergeStore";
import { useSecurityStore } from "../store/useSecurityStore";
import { useSplitStore } from "../store/useSplitStore";
import type { CompressionModeKey, TempDirStats } from "../types";
import { formatBytes } from "../utils/format";

export default function SettingsPage() {
  const health = useAppStore((s) => s.health);
  const healthError = useAppStore((s) => s.healthError);
  const loadingHealth = useAppStore((s) => s.loadingHealth);
  const refreshHealth = useAppStore((s) => s.refreshHealth);

  const defaultOutputDir = useAppStore((s) => s.defaultOutputDir);
  const setDefaultOutputDir = useAppStore((s) => s.setDefaultOutputDir);
  const defaultCompressionMode = useAppStore((s) => s.defaultCompressionMode);
  const setDefaultCompressionMode = useAppStore((s) => s.setDefaultCompressionMode);

  const [tempStats, setTempStats] = useState<TempDirStats | null>(null);
  const [tempMessage, setTempMessage] = useState<string | null>(null);
  const [clearingTemp, setClearingTemp] = useState(false);

  const anyTaskBusy =
    useCompressStore((s) => s.activeBatchId !== null) ||
    useMergeStore((s) => s.activeMergeJobId !== null) ||
    useSplitStore((s) => s.activeSplitJobId !== null) ||
    useEditorStore((s) => s.saving || s.loadingDoc) ||
    useConvertStore(
      (s) => s.isRunningLocal || s.activeRustJobId !== null || s.activeOfficeBatchId !== null,
    ) ||
    useSecurityStore((s) => s.activeJobId !== null || s.saving);

  async function loadTempStats() {
    try {
      const stats = await invoke<TempDirStats>("get_temp_dir_stats");
      setTempStats(stats);
    } catch (err) {
      setTempMessage(err instanceof Error ? err.message : String(err));
    }
  }

  useEffect(() => {
    void loadTempStats();
  }, []);

  async function handleChooseDefaultDir() {
    const selected = await open({ directory: true, multiple: false });
    if (typeof selected === "string") {
      setDefaultOutputDir(selected);
    }
  }

  async function handleClearTemp() {
    setClearingTemp(true);
    setTempMessage(null);
    try {
      const stats = await invoke<TempDirStats>("clear_temp_files");
      setTempStats(stats);
      setTempMessage("已清理暫存檔。");
    } catch (err) {
      setTempMessage(err instanceof Error ? err.message : String(err));
    } finally {
      setClearingTemp(false);
    }
  }

  return (
    <>
      <header className="page-header">
        <div>
          <h1 className="page-title">設定</h1>
          <p className="page-desc">管理預設輸出位置、暫存檔與本機 PDF 引擎狀態。</p>
        </div>
      </header>

      <div className="page-body">
        <section className="section">
          <h2 className="section-title">一般設定</h2>

          <div className="setting-row">
            <div>
              <div className="setting-title">預設輸出位置</div>
              <div className="setting-desc">
                {defaultOutputDir ?? "與來源檔案相同資料夾"}
              </div>
            </div>
            <div className="btn-group">
              <button className="btn btn-sm" onClick={() => void handleChooseDefaultDir()}>
                選擇資料夾
              </button>
              {defaultOutputDir && (
                <button className="btn btn-sm" onClick={() => setDefaultOutputDir(null)}>
                  恢復預設
                </button>
              )}
            </div>
          </div>

          <div className="setting-row">
            <div>
              <div className="setting-title">預設壓縮模式</div>
              <div className="setting-desc">啟動程式時的預設 PDF 壓縮模式。</div>
            </div>
            <div className="settings-select-wrap">
              <CustomSelect
                ariaLabel="預設壓縮模式"
                value={defaultCompressionMode}
                options={[
                  { value: "structureOnly", label: "結構最佳化" },
                  { value: "light", label: "輕度壓縮" },
                  { value: "standard", label: "標準壓縮" },
                  { value: "strong", label: "強力壓縮" },
                  { value: "custom", label: "自訂參數" },
                ]}
                onChange={(val) => {
                  const next = val as CompressionModeKey;
                  setDefaultCompressionMode(next);
                  if (!useCompressStore.getState().activeBatchId) {
                    useCompressStore.getState().setMode(next);
                  }
                }}
              />
            </div>
          </div>

          <div className="setting-row">
            <div>
              <div className="setting-title">暫存檔清理</div>
              <div className="setting-desc">
                {tempStats
                  ? `${tempStats.fileCount} 個檔案 · ${formatBytes(tempStats.totalBytes)} · ${tempStats.path}`
                  : "正在讀取暫存資料夾資訊..."}
              </div>
              {tempMessage && <div className="setting-desc">{tempMessage}</div>}
            </div>
            <button
              className="btn btn-sm"
              disabled={clearingTemp || anyTaskBusy}
              onClick={() => void handleClearTemp()}
            >
              {clearingTemp ? "清理中..." : "清理暫存檔"}
            </button>
          </div>
        </section>

        <section className="section">
          <div className="section-header">
            <h2 className="section-title">PDF 引擎狀態</h2>
            <button
              className="btn btn-sm"
              disabled={loadingHealth}
              onClick={() => void refreshHealth()}
            >
              {loadingHealth ? "檢查中..." : "重新檢查"}
            </button>
          </div>

          {healthError && <div className="notice notice-err">{healthError}</div>}

          {health && (
            <div>
              {health.engines.map((engine) => (
                <div key={engine.id} className="setting-row">
                  <div>
                    <div className="setting-title">{engine.name}</div>
                    <div className="setting-desc">
                      授權：{engine.license}
                      {engine.version ? ` · 版本：${engine.version}` : ""}
                    </div>
                    {engine.executablePath && (
                      <div className="setting-desc">路徑：{engine.executablePath}</div>
                    )}
                    {engine.note && <div className="setting-desc">{engine.note}</div>}
                  </div>
                  <span
                    className={`badge ${
                      engine.available
                        ? "badge-ok"
                        : engine.id === "ghostscript"
                          ? "badge-warn"
                          : "badge-err"
                    }`}
                  >
                    {engine.available
                      ? "可用"
                      : engine.id === "ghostscript"
                        ? "未安裝"
                        : "不可用"}
                  </span>
                </div>
              ))}
            </div>
          )}
        </section>

        <section className="section">
          <h2 className="section-title">關於與授權資訊</h2>
          <div className="setting-row">
            <div>
              <div className="setting-title">
                PDF Toolbox {health ? `v${health.appVersion}` : ""}
              </div>
              <div className="setting-desc">Windows 桌面本機 PDF 工具箱。</div>
              <div className="setting-desc">
                使用第三方開源元件：Tauri 2 (MIT/Apache-2.0)、qpdf (Apache-2.0)、PDF.js
                (Apache-2.0)、React &amp; Zustand (MIT)。完整條款見安裝目錄 THIRD_PARTY_NOTICES.txt。
              </div>
            </div>
          </div>
        </section>
      </div>
    </>
  );
}
