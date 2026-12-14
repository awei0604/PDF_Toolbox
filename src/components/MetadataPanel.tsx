import { useState, type KeyboardEvent, type ReactNode } from "react";
import { useSecurityStore } from "../store/useSecurityStore";
import type { PdfInfoResult, PermissionsInfo } from "../types";
import { describePageSize, formatBytes } from "../utils/format";
import {
  DIRECTION_LABELS,
  PAGE_LAYOUT_LABELS,
  PAGE_MODE_LABELS,
  ZOOM_LABELS,
  describeDate,
  hasDraftErrors,
  nowDateValue,
  validateDraft,
  type DateMode,
} from "../utils/metadata";

const LANG_SUGGESTIONS = ["zh-TW", "zh-CN", "en-US", "en-GB", "ja-JP", "ko-KR", "fr-FR", "de-DE"];

function describePrint(p: PermissionsInfo): string {
  if (p.printHigh) return "允許（高品質）";
  if (p.printLow) return "僅低解析度";
  return "不允許";
}

function allowed(value: boolean): string {
  return value ? "允許" : "不允許";
}

function ReadOnlyRow({ label, value }: { label: string; value: string | null | undefined }) {
  return (
    <div className="setting-row">
      <div className="setting-title">{label}</div>
      <div className="info-value">{value && value.length > 0 ? value : "—"}</div>
    </div>
  );
}

interface EditRowProps {
  label: string;
  display: string;
  dirty: boolean;
  open: boolean;
  onToggle: () => void;
  error?: string | null;
  children: ReactNode;
}

/** One list row: label on the left, clickable value on the right, editor expanding underneath. */
function EditRow({ label, display, dirty, open, onToggle, error, children }: EditRowProps) {
  return (
    <div className="info-item">
      <div className="setting-row">
        <div className="setting-title">{label}</div>
        <button
          type="button"
          className={`info-value info-value-editable${dirty ? " is-dirty" : ""}${error ? " has-error" : ""}`}
          aria-expanded={open}
          title="點擊以編輯"
          onClick={onToggle}
        >
          {display.length > 0 ? display : "—"}
        </button>
      </div>
      {open && <div className="info-editor">{children}</div>}
      {!open && error && <div className="info-editor-error">{error}</div>}
    </div>
  );
}

function GroupTitle({ children }: { children: ReactNode }) {
  return <div className="info-group-title">{children}</div>;
}

interface MetadataPanelProps {
  info: PdfInfoResult;
  /** Owner password required before the document may be modified. */
  locked: boolean;
}

export default function MetadataPanel({ info, locked }: MetadataPanelProps) {
  const draft = useSecurityStore((s) => s.draft);
  const baseline = useSecurityStore((s) => s.baseline);
  const hasUnsavedChanges = useSecurityStore((s) => s.hasUnsavedChanges);
  const saving = useSecurityStore((s) => s.saving);
  const saveError = useSecurityStore((s) => s.saveError);
  const saveNotice = useSecurityStore((s) => s.saveNotice);
  const patchDraft = useSecurityStore((s) => s.patchDraft);
  const addKeyword = useSecurityStore((s) => s.addKeyword);
  const removeKeyword = useSecurityStore((s) => s.removeKeyword);
  const addCustom = useSecurityStore((s) => s.addCustom);
  const patchCustom = useSecurityStore((s) => s.patchCustom);
  const removeCustom = useSecurityStore((s) => s.removeCustom);
  const resetDraft = useSecurityStore((s) => s.resetDraft);
  const saveMetadata = useSecurityStore((s) => s.saveMetadata);

  const [openKey, setOpenKey] = useState<string | null>(null);
  const [keywordInput, setKeywordInput] = useState("");

  const enc = info.encryption;
  const meta = info.metadata;
  const unreadable = info.status !== "ok" || !draft || !baseline || !meta;

  let encryptionText = "未加密";
  if (enc?.encrypted) {
    const parts = ["已加密"];
    if (enc.bits) parts.push(`${enc.bits} 位元${enc.method ? ` ${enc.method}` : ""}`);
    encryptionText = parts.join(" · ");
  }

  if (unreadable) {
    return (
      <section className="section">
        <div className="section-header">
          <h2 className="section-title">文件資訊</h2>
        </div>
        <div className="info-list">
          <ReadOnlyRow label="檔案名稱" value={info.fileName} />
          <ReadOnlyRow label="檔案大小" value={formatBytes(info.sizeBytes)} />
          <ReadOnlyRow label="加密狀態" value={encryptionText} />
          <div className="notice notice-info">
            此文件已加密，輸入開啟密碼後才能讀取頁數、頁面尺寸與文件屬性。
          </div>
        </div>
      </section>
    );
  }

  const errors = validateDraft(draft, meta.reservedKeys);
  const invalid = hasDraftErrors(errors);
  const canSave = hasUnsavedChanges && !invalid && !saving && !locked;
  const toggle = (key: string) => setOpenKey((cur) => (cur === key ? null : key));
  const closeOnEnter = (e: KeyboardEvent) => {
    if (e.key === "Enter" || e.key === "Escape") {
      e.preventDefault();
      setOpenKey(null);
    }
  };

  const textRow = (
    key: string,
    label: string,
    field: "title" | "author" | "subject" | "creator" | "producer" | "copyright",
    placeholder?: string,
  ) => (
    <EditRow
      label={label}
      display={draft[field]}
      dirty={draft[field] !== baseline[field]}
      open={openKey === key}
      onToggle={() => toggle(key)}
    >
      <input
        type="text"
        className="input-text"
        autoFocus
        value={draft[field]}
        placeholder={placeholder}
        disabled={saving}
        onChange={(e) => patchDraft({ [field]: e.target.value })}
        onKeyDown={closeOnEnter}
      />
    </EditRow>
  );

  const selectRow = (
    key: string,
    label: string,
    field: "pageLayout" | "zoom" | "pageMode" | "direction",
    labels: Record<string, string>,
    order: string[],
  ) => {
    const options = baseline[field] === "custom" ? [...order, "custom"] : order;
    return (
      <EditRow
        label={label}
        display={labels[draft[field]] ?? draft[field]}
        dirty={draft[field] !== baseline[field]}
        open={openKey === key}
        onToggle={() => toggle(key)}
      >
        <select
          className="input-select"
          autoFocus
          value={draft[field]}
          disabled={saving}
          onChange={(e) => patchDraft({ [field]: e.target.value })}
          onKeyDown={closeOnEnter}
        >
          {options.map((o) => (
            <option key={o} value={o}>
              {labels[o]}
            </option>
          ))}
        </select>
      </EditRow>
    );
  };

  const dateRow = (kind: "creation" | "mod") => {
    const isCreation = kind === "creation";
    const mode = isCreation ? draft.creationMode : draft.modMode;
    const local = isCreation ? draft.creationLocal : draft.modLocal;
    const tz = isCreation ? draft.creationTz : draft.modTz;
    const dirty = isCreation
      ? draft.creationMode !== baseline.creationMode || draft.creationLocal !== baseline.creationLocal
      : draft.modMode !== baseline.modMode || draft.modLocal !== baseline.modLocal;
    const patch = (m: DateMode, l: string) =>
      patchDraft(isCreation ? { creationMode: m as "keep" | "custom", creationLocal: l } : { modMode: m, modLocal: l });
    const original = isCreation ? meta.creationDate : meta.modDate;
    const shown =
      mode === "keep"
        ? describeDate("custom", original?.local ?? "", original?.tz ?? "")
        : describeDate(mode, local, tz);
    return (
      <EditRow
        label={isCreation ? "建立日期" : "修改日期"}
        display={shown}
        dirty={dirty}
        open={openKey === kind}
        onToggle={() => toggle(kind)}
        error={isCreation ? errors.creationDate : errors.modDate}
      >
        <div className="info-editor-fields">
          <select
            className="input-select"
            value={mode}
            disabled={saving}
            onChange={(e) => {
              const next = e.target.value as DateMode;
              const seed =
                next === "custom"
                  ? local || original?.local || nowDateValue().local
                  : (original?.local ?? "");
              patch(next, seed);
            }}
          >
            <option value="keep">保留原值</option>
            {!isCreation && <option value="auto">儲存時自動更新為現在</option>}
            <option value="custom">自訂日期時間</option>
          </select>
          {mode === "custom" && (
            <input
              type="datetime-local"
              step={1}
              className="input-text input-date"
              value={local}
              disabled={saving}
              onChange={(e) => patch("custom", e.target.value)}
            />
          )}
        </div>
        {(isCreation ? errors.creationDate : errors.modDate) && (
          <div className="info-editor-error">{isCreation ? errors.creationDate : errors.modDate}</div>
        )}
      </EditRow>
    );
  };

  const keywordsDirty = draft.keywords.join("\u0000") !== baseline.keywords.join("\u0000");
  const commitKeyword = () => {
    if (keywordInput.trim()) {
      addKeyword(keywordInput);
      setKeywordInput("");
    }
  };

  return (
    <section className="section">
      <div className="section-header">
        <h2 className="section-title">文件資訊</h2>
        <span className="meta-text">點擊右側數值即可編輯</span>
      </div>

      <div className="info-list">
        <GroupTitle>檔案</GroupTitle>
        <ReadOnlyRow label="檔案名稱" value={info.fileName} />
        <ReadOnlyRow label="檔案大小" value={formatBytes(info.sizeBytes)} />
        <ReadOnlyRow label="頁數" value={info.pageCount !== null ? `${info.pageCount} 頁` : null} />
        <div className="setting-row">
          <div className="setting-title">頁面尺寸</div>
          <div className="info-value">
            {info.pageSizes.length === 0 ? (
              "—"
            ) : (
              <ul className="info-sublist">
                {info.pageSizes.map((size) => (
                  <li key={`${size.widthPt}x${size.heightPt}`}>
                    {describePageSize(size.widthPt, size.heightPt)}
                    {info.pageSizes.length > 1 ? ` · ${size.count} 頁` : ""}
                  </li>
                ))}
              </ul>
            )}
          </div>
        </div>
        <ReadOnlyRow label="PDF 版本" value={info.pdfVersion} />
        <ReadOnlyRow label="加密狀態" value={encryptionText} />
        {enc?.encrypted && enc.permissions && (
          <>
            <ReadOnlyRow label="列印權限" value={describePrint(enc.permissions)} />
            <ReadOnlyRow label="複製文字與圖片" value={allowed(enc.permissions.extract)} />
            <ReadOnlyRow label="編輯內容" value={allowed(enc.permissions.modifyOther)} />
            <ReadOnlyRow
              label="註解與表單"
              value={allowed(enc.permissions.modifyAnnotations && enc.permissions.modifyForms)}
            />
            <ReadOnlyRow label="組合頁面" value={allowed(enc.permissions.modifyAssembly)} />
          </>
        )}

        <GroupTitle>基本描述</GroupTitle>
        {textRow("title", "標題", "title")}
        {textRow("author", "作者", "author")}
        {textRow("subject", "主旨", "subject")}
        <EditRow
          label="關鍵字"
          display={draft.keywords.join(", ")}
          dirty={keywordsDirty}
          open={openKey === "keywords"}
          onToggle={() => toggle("keywords")}
        >
          <div className="tag-box">
            {draft.keywords.map((word) => (
              <span key={word} className="tag">
                {word}
                <button
                  type="button"
                  className="tag-remove"
                  aria-label={`移除關鍵字 ${word}`}
                  disabled={saving}
                  onClick={() => removeKeyword(word)}
                >
                  ×
                </button>
              </span>
            ))}
            <input
              type="text"
              className="tag-input"
              autoFocus
              value={keywordInput}
              placeholder="輸入後按 Enter 或逗號新增"
              disabled={saving}
              onChange={(e) => {
                const value = e.target.value;
                if (/[,，;；]/.test(value)) {
                  addKeyword(value);
                  setKeywordInput("");
                } else {
                  setKeywordInput(value);
                }
              }}
              onBlur={commitKeyword}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  commitKeyword();
                } else if (e.key === "Backspace" && keywordInput === "" && draft.keywords.length > 0) {
                  removeKeyword(draft.keywords[draft.keywords.length - 1]);
                } else if (e.key === "Escape") {
                  setKeywordInput("");
                  setOpenKey(null);
                }
              }}
            />
          </div>
        </EditRow>

        <GroupTitle>系統與版權資訊</GroupTitle>
        {textRow("creator", "應用程式", "creator")}
        {textRow("producer", "PDF 製作程式", "producer")}
        {dateRow("creation")}
        {dateRow("mod")}
        {textRow("copyright", "版權聲明", "copyright", "選填，例如 © 2026 公司名稱")}

        <GroupTitle>初始檢視</GroupTitle>
        {selectRow("pageLayout", "頁面版面", "pageLayout", PAGE_LAYOUT_LABELS, [
          "default",
          "singlePage",
          "oneColumn",
          "twoPageLeft",
          "twoColumnLeft",
        ])}
        {selectRow("zoom", "預設縮放", "zoom", ZOOM_LABELS, [
          "default",
          "fitPage",
          "fitWidth",
          "actual",
        ])}
        {selectRow("pageMode", "導覽面板", "pageMode", PAGE_MODE_LABELS, [
          "useNone",
          "useOutlines",
          "useThumbs",
        ])}
        <EditRow
          label="視窗標題顯示"
          display={draft.displayDocTitle ? "顯示文件標題" : "顯示檔名"}
          dirty={draft.displayDocTitle !== baseline.displayDocTitle}
          open={openKey === "displayDocTitle"}
          onToggle={() => toggle("displayDocTitle")}
        >
          <label className="switch-label">
            <input
              type="checkbox"
              role="switch"
              checked={draft.displayDocTitle}
              disabled={saving}
              onChange={(e) => patchDraft({ displayDocTitle: e.target.checked })}
            />
            <span>{draft.displayDocTitle ? "視窗標題列顯示文件標題" : "視窗標題列顯示檔名"}</span>
          </label>
        </EditRow>

        <GroupTitle>進階設定</GroupTitle>
        <EditRow
          label="文件語言"
          display={draft.lang}
          dirty={draft.lang !== baseline.lang}
          open={openKey === "lang"}
          onToggle={() => toggle("lang")}
          error={errors.lang}
        >
          <input
            type="text"
            className="input-text"
            list="pdf-lang-suggestions"
            autoFocus
            value={draft.lang}
            placeholder="例如 zh-TW、en-US、ja-JP"
            disabled={saving}
            onChange={(e) => patchDraft({ lang: e.target.value })}
            onKeyDown={closeOnEnter}
          />
          <datalist id="pdf-lang-suggestions">
            {LANG_SUGGESTIONS.map((l) => (
              <option key={l} value={l} />
            ))}
          </datalist>
          {errors.lang && <div className="info-editor-error">{errors.lang}</div>}
        </EditRow>
        {selectRow("direction", "閱讀方向", "direction", DIRECTION_LABELS, ["default", "l2r", "r2l"])}

        <GroupTitle>自訂欄位</GroupTitle>
        {draft.custom.map((prop) => {
          const original = baseline.custom.find((c) => c.id === prop.id);
          const dirty = !original || original.key !== prop.key || original.value !== prop.value;
          return (
            <EditRow
              key={prop.id}
              label={prop.key.trim() || "（未命名）"}
              display={prop.value}
              dirty={dirty}
              open={openKey === prop.id}
              onToggle={() => toggle(prop.id)}
              error={errors.custom[prop.id]}
            >
              <div className="info-editor-fields">
                <label className="field-label field-stack">
                  欄位名稱
                  <input
                    type="text"
                    className="input-text"
                    autoFocus={prop.key === ""}
                    value={prop.key}
                    disabled={saving}
                    onChange={(e) => patchCustom(prop.id, { key: e.target.value })}
                  />
                </label>
                <label className="field-label field-stack">
                  欄位數值
                  <input
                    type="text"
                    className="input-text"
                    value={prop.value}
                    disabled={saving}
                    onChange={(e) => patchCustom(prop.id, { value: e.target.value })}
                    onKeyDown={closeOnEnter}
                  />
                </label>
                <button
                  type="button"
                  className="btn btn-sm btn-danger"
                  disabled={saving}
                  onClick={() => {
                    removeCustom(prop.id);
                    setOpenKey(null);
                  }}
                >
                  刪除
                </button>
              </div>
              {errors.custom[prop.id] && (
                <div className="info-editor-error">{errors.custom[prop.id]}</div>
              )}
            </EditRow>
          );
        })}
        <div className="info-item">
          <div className="setting-row">
            <div className="setting-title">
              {draft.custom.length === 0 ? "尚無自訂欄位" : "新增更多欄位"}
            </div>
            <button
              type="button"
              className="btn btn-sm"
              disabled={saving}
              onClick={() => setOpenKey(addCustom())}
            >
              ＋ 新增自訂欄位
            </button>
          </div>
        </div>
      </div>

      {meta.hasXmp && (
        <p className="meta-text">
          此文件另含 XMP 中繼資料，本工具只更新文件資訊（Info）與檢視設定，其他軟體可能仍顯示 XMP 中的舊值。
        </p>
      )}
      {locked && (
        <div className="notice notice-warn">
          此文件設有使用限制，需先驗證「擁有者密碼」才能修改並儲存屬性。
        </div>
      )}
      {saveError && <div className="notice notice-err">{saveError}</div>}
      {saveNotice && !hasUnsavedChanges && <div className="notice notice-ok">{saveNotice}</div>}

      <div className="action-bar action-bar-sticky">
        <span className="meta-text">
          {saving
            ? "正在寫入並驗證..."
            : invalid
              ? "有欄位需要修正才能儲存"
              : hasUnsavedChanges
                ? "有尚未儲存的變更"
                : "沒有未儲存的變更"}
        </span>
        <div className="btn-group">
          <button
            className="btn"
            disabled={!hasUnsavedChanges || saving}
            onClick={() => {
              resetDraft();
              setOpenKey(null);
            }}
          >
            還原變更
          </button>
          <button className="btn btn-primary" disabled={!canSave} onClick={() => void saveMetadata()}>
            {saving ? "儲存中..." : "儲存"}
          </button>
        </div>
      </div>
    </section>
  );
}
