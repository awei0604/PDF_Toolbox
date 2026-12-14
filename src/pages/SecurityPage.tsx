import { useMemo, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { invoke } from "@tauri-apps/api/core";
import UploadDropzone from "../components/UploadDropzone";
import { useAppStore } from "../store/useAppStore";
import { hasRestrictions, useSecurityStore } from "../store/useSecurityStore";
import MetadataPanel from "../components/MetadataPanel";
import type { PrintPermission, SecurityTab } from "../types";
import { formatBytes } from "../utils/format";

interface SecurityPageProps {
  isDragging: boolean;
}

const MAX_PASSWORD_BYTES = 127;

function utf8Length(text: string): number {
  return new TextEncoder().encode(text).length;
}
export default function SecurityPage({ isDragging }: SecurityPageProps) {
  const defaultOutputDir = useAppStore((s) => s.defaultOutputDir);

  const tab = useSecurityStore((s) => s.tab);
  const info = useSecurityStore((s) => s.info);
  const inspecting = useSecurityStore((s) => s.inspecting);
  const sourcePassword = useSecurityStore((s) => s.sourcePassword);
  const userPassword = useSecurityStore((s) => s.userPassword);
  const confirmPassword = useSecurityStore((s) => s.confirmPassword);
  const ownerPassword = useSecurityStore((s) => s.ownerPassword);
  const permissions = useSecurityStore((s) => s.permissions);
  const outputDir = useSecurityStore((s) => s.outputDir);
  const activeJobId = useSecurityStore((s) => s.activeJobId);
  const result = useSecurityStore((s) => s.result);
  const error = useSecurityStore((s) => s.error);
  const cancelled = useSecurityStore((s) => s.cancelled);
  const saving = useSecurityStore((s) => s.saving);

  const setTab = useSecurityStore((s) => s.setTab);
  const openFile = useSecurityStore((s) => s.openFile);
  const unlock = useSecurityStore((s) => s.unlock);
  const closeFile = useSecurityStore((s) => s.closeFile);
  const setSourcePassword = useSecurityStore((s) => s.setSourcePassword);
  const setUserPassword = useSecurityStore((s) => s.setUserPassword);
  const setConfirmPassword = useSecurityStore((s) => s.setConfirmPassword);
  const setOwnerPassword = useSecurityStore((s) => s.setOwnerPassword);
  const setPermissions = useSecurityStore((s) => s.setPermissions);
  const setOutputDir = useSecurityStore((s) => s.setOutputDir);
  const startJob = useSecurityStore((s) => s.startJob);
  const cancelJob = useSecurityStore((s) => s.cancelJob);

  const [showPasswords, setShowPasswords] = useState(false);
  const [revealError, setRevealError] = useState<string | null>(null);

  const isRunning = activeJobId !== null;
  const passwordType = showPasswords ? "text" : "password";
  const enc = info?.encryption ?? null;
  const sourceEncrypted = Boolean(enc?.encrypted);
  const sourceLocked = info !== null && info.status !== "ok" && info.status !== "error";
  const sourceReadable = info !== null && info.status === "ok";
  const restrictedByOwner = Boolean(
    sourceReadable &&
      enc?.encrypted &&
      !enc.ownerPasswordMatched &&
      enc.permissions &&
      !(
        enc.permissions.printHigh &&
        enc.permissions.printLow &&
        enc.permissions.extract &&
        enc.permissions.modify &&
        enc.permissions.modifyAnnotations &&
        enc.permissions.modifyAssembly &&
        enc.permissions.modifyForms &&
        enc.permissions.modifyOther
      ),
  );

  const restricted = hasRestrictions(permissions);

  const encryptIssue = useMemo<string | null>(() => {
    if (userPassword.length === 0 && ownerPassword.length === 0) {
      return "請輸入開啟密碼，或輸入擁有者密碼並設定權限限制。";
    }
    if (userPassword.length === 0 && !restricted) {
      return "只設定擁有者密碼時，需至少限制一項權限，否則文件不會受到保護。";
    }
    if (userPassword.length > 0 && confirmPassword !== userPassword) {
      return "兩次輸入的開啟密碼不一致。";
    }
    if (restricted && ownerPassword.length === 0) {
      return "設定權限限制時必須輸入擁有者密碼。";
    }
    if (restricted && ownerPassword === userPassword) {
      return "擁有者密碼不可與開啟密碼相同。";
    }
    for (const [label, value] of [
      ["開啟密碼", userPassword],
      ["擁有者密碼", ownerPassword],
    ] as const) {
      if (/[\r\n]/.test(value)) return `${label}不可包含換行字元。`;
      if (utf8Length(value) > MAX_PASSWORD_BYTES) {
        return `${label}過長（上限 ${MAX_PASSWORD_BYTES} 位元組，中文字約佔 3 位元組）。`;
      }
    }
    return null;
  }, [userPassword, confirmPassword, ownerPassword, restricted]);

  const canEncrypt =
    !isRunning && sourceReadable && encryptIssue === null && !restrictedByOwner;
  const canDecrypt = !isRunning && sourceReadable && sourceEncrypted && !restrictedByOwner;

  async function handleSelectFile() {
    const selected = await open({
      multiple: false,
      filters: [{ name: "PDF 文件", extensions: ["pdf"] }],
    });
    if (typeof selected === "string") {
      await openFile(selected);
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

  const tabs: Array<{ key: SecurityTab; label: string }> = [
    { key: "info", label: "文件資訊" },
    { key: "encrypt", label: "加密與權限" },
    { key: "decrypt", label: "移除密碼" },
  ];

  return (
    <>
      <header className="page-header">
        <div>
          <h1 className="page-title">PDF 安全</h1>
          <p className="page-desc">檢視文件資訊、加上開啟密碼與權限限制，或在提供密碼後移除保護。</p>
        </div>
        {info && (
          <div className="btn-group">
            <button
              className="btn"
              onClick={() => void handleSelectFile()}
              disabled={isRunning || inspecting || saving}
            >
              {inspecting ? "讀取中..." : "更換檔案"}
            </button>
            <button className="btn" onClick={() => void closeFile()} disabled={isRunning || saving}>
              移除
            </button>
          </div>
        )}
      </header>

      <div className="page-body">
        {!info ? (
          <section className="section">
            <UploadDropzone
              title="點擊或拖放單一 PDF 檔案至此"
              hint="選擇要檢視資訊、加密或移除密碼的文件"
              isDragging={isDragging}
              loading={inspecting}
              onSelect={() => void handleSelectFile()}
            />
            {error && <div className="notice notice-err">{error}</div>}
          </section>
        ) : (
          <>
            <section className="section">
              <div className="section-header">
                <h2 className="section-title">來源文件</h2>
                {isDragging && <span className="badge badge-active">放開即可更換 PDF</span>}
              </div>
              <div className="file-list">
                <div className="file-row">
                  <div className="file-info">
                    <div className="file-name" title={info.fileName}>
                      {info.fileName}
                    </div>
                    <div className="file-sub" title={info.path}>
                      {formatBytes(info.sizeBytes)}
                      {info.pageCount !== null ? ` · 共 ${info.pageCount} 頁` : ""}
                    </div>
                    {info.status === "error" && info.error && (
                      <div className="file-error">{info.error}</div>
                    )}
                  </div>
                  <div />
                  <span
                    className={`badge ${
                      info.status === "error"
                        ? "badge-err"
                        : sourceEncrypted
                          ? "badge-warn"
                          : "badge-neutral"
                    }`}
                  >
                    {info.status === "error" ? "無法處理" : sourceEncrypted ? "已加密" : "未加密"}
                  </span>
                  <div />
                </div>
              </div>
            </section>

            {info.status !== "error" && sourceEncrypted && (
              <section className="section">
                <div className="section-header">
                  <h2 className="section-title">目前文件密碼</h2>
                </div>
                <div className="inline-fields">
                  <label className="field-label">
                    密碼
                    <input
                      type={passwordType}
                      className="input-text"
                      autoComplete="off"
                      spellCheck={false}
                      value={sourcePassword}
                      disabled={isRunning || inspecting}
                      placeholder="開啟密碼或擁有者密碼"
                      onChange={(e) => setSourcePassword(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") void unlock();
                      }}
                    />
                  </label>
                  <button
                    className="btn btn-sm"
                    disabled={isRunning || inspecting || sourcePassword.length === 0}
                    onClick={() => void unlock()}
                  >
                    {inspecting ? "驗證中..." : "驗證密碼"}
                  </button>
                  <label className="checkbox-label">
                    <input
                      type="checkbox"
                      checked={showPasswords}
                      onChange={(e) => setShowPasswords(e.target.checked)}
                    />
                    顯示密碼
                  </label>
                </div>
                {info.status === "wrongPassword" && (
                  <div className="notice notice-err">密碼不正確，請重新輸入。</div>
                )}
                {info.status === "needsPassword" && (
                  <div className="notice notice-info">此文件需要密碼才能讀取，請輸入後按「驗證密碼」。</div>
                )}
                {sourceReadable && enc?.ownerPasswordMatched && (
                  <div className="notice notice-ok">已驗證為擁有者密碼，可變更加密設定或移除密碼。</div>
                )}
                {sourceReadable && !enc?.ownerPasswordMatched && !restrictedByOwner && (
                  <div className="notice notice-ok">
                    {sourcePassword.length > 0
                      ? "已驗證開啟密碼；此文件沒有權限限制。"
                      : "此文件不需要開啟密碼；沒有權限限制。"}
                  </div>
                )}
                {restrictedByOwner && (
                  <div className="notice notice-warn">
                    此文件設有使用限制（目前只驗證了開啟密碼或無密碼）。若要變更加密設定或移除密碼，
                    必須輸入「擁有者密碼」；本工具不會繞過文件權限。
                  </div>
                )}
              </section>
            )}

            <div className="tab-bar" role="tablist" aria-label="安全功能">
              {tabs.map((t) => (
                <button
                  key={t.key}
                  type="button"
                  role="tab"
                  aria-selected={tab === t.key}
                  className={`tab-btn ${tab === t.key ? "active" : ""}`}
                  disabled={isRunning}
                  onClick={() => setTab(t.key)}
                >
                  {t.label}
                </button>
              ))}
            </div>

            {tab === "info" && <MetadataPanel info={info} locked={restrictedByOwner} />}

            {tab === "encrypt" && (
              <section className="section">
                <div className="section-header">
                  <h2 className="section-title">加密設定（AES-256）</h2>
                  {!sourceEncrypted && (
                    <label className="checkbox-label">
                      <input
                        type="checkbox"
                        checked={showPasswords}
                        onChange={(e) => setShowPasswords(e.target.checked)}
                      />
                      顯示密碼
                    </label>
                  )}
                </div>

                {sourceEncrypted && (
                  <div className="notice notice-info">
                    此文件目前已加密。輸出的新檔案會以下列設定取代原本的加密與權限。
                  </div>
                )}
                {sourceLocked && (
                  <div className="notice notice-warn">請先於上方輸入並驗證目前文件密碼。</div>
                )}

                <div className="form-grid">
                  <label className="field-label field-stack">
                    開啟密碼（開啟文件時需要輸入）
                    <input
                      type={passwordType}
                      className="input-text"
                      autoComplete="off"
                      spellCheck={false}
                      value={userPassword}
                      disabled={isRunning}
                      onChange={(e) => setUserPassword(e.target.value)}
                    />
                  </label>
                  <label className="field-label field-stack">
                    確認開啟密碼
                    <input
                      type={passwordType}
                      className="input-text"
                      autoComplete="off"
                      spellCheck={false}
                      value={confirmPassword}
                      disabled={isRunning || userPassword.length === 0}
                      onChange={(e) => setConfirmPassword(e.target.value)}
                    />
                  </label>
                  <label className="field-label field-stack">
                    擁有者密碼（變更權限與移除限制時需要{restricted ? "，必填" : "，可留空"}）
                    <input
                      type={passwordType}
                      className="input-text"
                      autoComplete="off"
                      spellCheck={false}
                      value={ownerPassword}
                      disabled={isRunning}
                      onChange={(e) => setOwnerPassword(e.target.value)}
                    />
                  </label>
                </div>

                <div className="section-header">
                  <h2 className="section-title">使用權限</h2>
                </div>
                <div className="inline-fields">
                  <label className="field-label">
                    列印
                    <select
                      className="input-select"
                      value={permissions.print}
                      disabled={isRunning}
                      onChange={(e) => setPermissions({ print: e.target.value as PrintPermission })}
                    >
                      <option value="full">允許（高品質）</option>
                      <option value="low">僅低解析度</option>
                      <option value="none">不允許</option>
                    </select>
                  </label>
                  <label className="checkbox-label">
                    <input
                      type="checkbox"
                      checked={permissions.extract}
                      disabled={isRunning}
                      onChange={(e) => setPermissions({ extract: e.target.checked })}
                    />
                    允許複製文字與圖片
                  </label>
                  <label className="checkbox-label">
                    <input
                      type="checkbox"
                      checked={permissions.modify}
                      disabled={isRunning}
                      onChange={(e) => setPermissions({ modify: e.target.checked })}
                    />
                    允許編輯內容
                  </label>
                  <label className="checkbox-label">
                    <input
                      type="checkbox"
                      checked={permissions.annotate}
                      disabled={isRunning}
                      onChange={(e) => setPermissions({ annotate: e.target.checked })}
                    />
                    允許註解與填寫表單
                  </label>
                  <label className="checkbox-label">
                    <input
                      type="checkbox"
                      checked={permissions.assemble}
                      disabled={isRunning}
                      onChange={(e) => setPermissions({ assemble: e.target.checked })}
                    />
                    允許組合頁面
                  </label>
                </div>
                <p className="meta-text">
                  權限限制需由閱讀器自行遵守，並非所有程式都會強制執行；真正的保護來自開啟密碼。
                  忘記密碼將無法復原，請妥善保存。
                </p>
                {encryptIssue && (userPassword.length > 0 || ownerPassword.length > 0) && (
                  <div className="notice notice-warn">{encryptIssue}</div>
                )}
              </section>
            )}

            {tab === "decrypt" && (
              <section className="section">
                <div className="section-header">
                  <h2 className="section-title">移除密碼</h2>
                </div>
                {info.status === "error" ? (
                  <div className="notice notice-err">此文件無法處理，請更換檔案。</div>
                ) : !sourceEncrypted ? (
                  <div className="notice notice-info">此文件沒有加密，不需要移除密碼。</div>
                ) : (
                  <p className="meta-text">
                    必須先在上方驗證正確的密碼。若文件設有使用限制，需要擁有者密碼才能移除；
                    本工具不會繞過密碼或權限。輸出為不加密的新檔案，原始檔案不會被修改。
                  </p>
                )}
              </section>
            )}

            {(tab === "encrypt" || tab === "decrypt") && info.status !== "error" && (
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
            )}

            {error && info.status !== "error" && <div className="notice notice-err">{error}</div>}
            {revealError && <div className="notice notice-err">{revealError}</div>}
            {cancelled && <div className="notice notice-warn">已取消處理，沒有產生輸出檔案。</div>}

            {(tab === "encrypt" || tab === "decrypt") && info.status !== "error" && (
              <div className="action-bar">
                <span className="meta-text">
                  {isRunning
                    ? tab === "encrypt"
                      ? "正在加密並驗證輸出檔案..."
                      : "正在移除密碼並驗證輸出檔案..."
                    : ""}
                </span>
                <div className="btn-group">
                  {isRunning ? (
                    <button className="btn btn-danger" onClick={() => void cancelJob()}>
                      取消處理
                    </button>
                  ) : tab === "encrypt" ? (
                    <button
                      className="btn btn-primary"
                      disabled={!canEncrypt}
                      onClick={() => void startJob("encrypt")}
                    >
                      加密並另存新檔
                    </button>
                  ) : (
                    <button
                      className="btn btn-primary"
                      disabled={!canDecrypt}
                      onClick={() => void startJob("decrypt")}
                    >
                      移除密碼並另存新檔
                    </button>
                  )}
                </div>
              </div>
            )}

            {result && (
              <section className="section">
                <div className="section-header">
                  <h2 className="section-title">
                    {result.action === "encrypt" ? "已加密" : "已移除密碼"}
                  </h2>
                </div>
                <div className="file-list">
                  <div className="file-row">
                    <div className="file-info">
                      <div className="file-name" title={result.outputPath}>
                        {result.outputPath.split(/[\\/]/).pop()}
                      </div>
                      <div className="file-sub" title={result.outputPath}>
                        {result.outputPath}
                      </div>
                    </div>
                    <div className="file-metrics">
                      {result.pageCount !== null ? `${result.pageCount} 頁` : ""}
                      {result.sizeBytes !== null ? ` · ${formatBytes(result.sizeBytes)}` : ""}
                    </div>
                    <span className="badge badge-ok">已驗證</span>
                    <button
                      className="btn btn-sm"
                      onClick={() => void handleReveal(result.outputPath)}
                    >
                      開啟資料夾
                    </button>
                  </div>
                </div>
                <p className="meta-text">
                  {result.action === "encrypt"
                    ? "已確認輸出檔案可用所設密碼開啟，且未輸入密碼時無法開啟。"
                    : "已確認輸出檔案可直接開啟，且頁數與來源一致。"}
                </p>
              </section>
            )}
          </>
        )}
      </div>
    </>
  );
}
