import { useState, type ReactNode } from "react";
import CustomSelect from "./CustomSelect";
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

const LANG_OPTIONS = [
  { value: "", label: "未指定" },
  { value: "zh-TW", label: "繁體中文 (zh-TW)" },
  { value: "zh-CN", label: "簡體中文 (zh-CN)" },
  { value: "en-US", label: "英文 (en-US)" },
  { value: "en-GB", label: "英文 (en-GB)" },
  { value: "ja-JP", label: "日文 (ja-JP)" },
  { value: "ko-KR", label: "韓文 (ko-KR)" },
  { value: "fr-FR", label: "法文 (fr-FR)" },
  { value: "de-DE", label: "德文 (de-DE)" },
];

function describePrint(p: PermissionsInfo): string {
  if (p.printHigh) return "允許（高品質）";
  if (p.printLow) return "僅低解析度";
  return "不允許";
}

function allowed(value: boolean): string {
  return value ? "允許" : "不允許";
}

function ReadOnlyRow({ label, value }: { label: string; value: string | null | undefined }) {
  const display = value && value.length > 0 ? value : "—";
  return (
    <div className="info-item">
      <div className="setting-row info-row">
        <div className="setting-title">{label}</div>
        <div className="info-inline-cell">
          <div className="info-inline-box info-inline-readonly" title={display}>
            <span className="info-readonly-text">{display}</span>
          </div>
        </div>
      </div>
    </div>
  );
}

function InlineRow({
  label,
  error,
  children,
}: {
  label: ReactNode;
  error?: string | null;
  children: ReactNode;
}) {
  return (
    <div className="info-item">
      <div className="setting-row info-row">
        <div className="setting-title">{label}</div>
        <div className="info-inline-cell">{children}</div>
      </div>
      {error && <div className="info-editor-error">{error}</div>}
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

  const pageSizesText =
    info.pageSizes.length === 0
      ? "—"
      : info.pageSizes
          .map(
            (size) =>
              `${describePageSize(size.widthPt, size.heightPt)}${info.pageSizes.length > 1 ? ` (${size.count} 頁)` : ""}`,
          )
          .join("；");

  const textRow = (
    label: string,
    field: "title" | "author" | "subject" | "creator" | "producer" | "copyright",
    placeholder = "—",
  ) => {
    const dirty = draft[field] !== baseline[field];
    return (
      <InlineRow label={label}>
        <div className={`info-inline-box${dirty ? " is-dirty" : ""}`} title={draft[field] || undefined}>
          <input
            type="text"
            className="info-inline-input"
            value={draft[field]}
            placeholder={placeholder}
            disabled={saving}
            aria-label={label}
            title={draft[field] || undefined}
            onChange={(e) => patchDraft({ [field]: e.target.value })}
          />
        </div>
      </InlineRow>
    );
  };

  const selectRow = (
    label: string,
    field: "pageLayout" | "zoom" | "pageMode" | "direction",
    labels: Record<string, string>,
    order: string[],
  ) => {
    const keys = baseline[field] === "custom" ? [...order, "custom"] : order;
    const options = keys.map((k) => ({ value: k, label: labels[k] ?? k }));
    const dirty = draft[field] !== baseline[field];
    return (
      <InlineRow label={label}>
        <CustomSelect
          value={draft[field]}
          options={options}
          disabled={saving}
          dirty={dirty}
          ariaLabel={label}
          onChange={(next) => patchDraft({ [field]: next })}
        />
      </InlineRow>
    );
  };

  const dateRow = (kind: "creation" | "mod") => {
    const isCreation = kind === "creation";
    const label = isCreation ? "建立日期" : "修改日期";
    const mode = isCreation ? draft.creationMode : draft.modMode;
    const local = isCreation ? draft.creationLocal : draft.modLocal;
    const dirty = isCreation
      ? draft.creationMode !== baseline.creationMode || draft.creationLocal !== baseline.creationLocal
      : draft.modMode !== baseline.modMode || draft.modLocal !== baseline.modLocal;
    const patch = (m: DateMode, l: string) =>
      patchDraft(
        isCreation
          ? { creationMode: m as "keep" | "custom", creationLocal: l }
          : { modMode: m, modLocal: l },
      );
    const original = isCreation ? meta.creationDate : meta.modDate;
    const originalText = describeDate("custom", original?.local ?? "", original?.tz ?? "");
    const fieldError = isCreation ? errors.creationDate : errors.modDate;
    const modeOptions = isCreation
      ? [
          { value: "keep", label: "保留原值" },
          { value: "custom", label: "自訂" },
        ]
      : [
          { value: "keep", label: "保留原值" },
          { value: "auto", label: "自動更新" },
          { value: "custom", label: "自訂" },
        ];

    return (
      <InlineRow label={label} error={fieldError}>
        <div
          className={`info-inline-box info-inline-box-date${dirty ? " is-dirty" : ""}${fieldError ? " has-error" : ""}`}
        >
          {mode === "keep" && (
            <span className="info-inline-date-text" title={originalText || "—"}>
              {originalText || "—"}
            </span>
          )}
          {mode === "auto" && (
            <span className="info-inline-date-text" title="儲存時自動更新為現在">
              儲存時自動更新
            </span>
          )}
          {mode === "custom" && (
            <input
              type="datetime-local"
              step={1}
              className="info-inline-date-input"
              value={local}
              disabled={saving}
              aria-label={`${label}時間`}
              onChange={(e) => patch("custom", e.target.value)}
            />
          )}
          <CustomSelect
            compact
            value={mode}
            options={modeOptions}
            disabled={saving}
            dirty={dirty}
            ariaLabel={`${label}模式`}
            onChange={(nextVal) => {
              const next = nextVal as DateMode;
              const seed =
                next === "custom"
                  ? local || original?.local || nowDateValue().local
                  : (original?.local ?? "");
              patch(next, seed);
            }}
          />
        </div>
      </InlineRow>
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
        <span className="meta-text">點擊右側可編輯欄位即可原地修改</span>
      </div>

      <div className="info-list">
        <GroupTitle>檔案</GroupTitle>
        <ReadOnlyRow label="檔案名稱" value={info.fileName} />
        <ReadOnlyRow label="檔案大小" value={formatBytes(info.sizeBytes)} />
        <ReadOnlyRow label="頁數" value={info.pageCount !== null ? `${info.pageCount} 頁` : null} />
        <ReadOnlyRow label="頁面尺寸" value={pageSizesText} />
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
        {textRow("標題", "title")}
        {textRow("作者", "author")}
        {textRow("主旨", "subject")}
        <InlineRow label="關鍵字">
          <div className={`info-inline-box info-inline-tags${keywordsDirty ? " is-dirty" : ""}`}>
            {draft.keywords.map((word) => (
              <span key={word} className="tag" title={word}>
                <span className="tag-text">{word}</span>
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
              className="info-inline-tag-input"
              value={keywordInput}
              placeholder={draft.keywords.length === 0 ? "輸入後按 Enter 或逗號" : "新增..."}
              disabled={saving}
              aria-label="關鍵字"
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
                } else if (
                  e.key === "Backspace" &&
                  keywordInput === "" &&
                  draft.keywords.length > 0
                ) {
                  removeKeyword(draft.keywords[draft.keywords.length - 1]);
                }
              }}
            />
          </div>
        </InlineRow>

        <GroupTitle>系統與版權資訊</GroupTitle>
        {textRow("應用程式", "creator")}
        {textRow("PDF 製作程式", "producer")}
        {dateRow("creation")}
        {dateRow("mod")}
        {textRow("版權聲明", "copyright", "選填")}

        <GroupTitle>初始檢視</GroupTitle>
        {selectRow("頁面版面", "pageLayout", PAGE_LAYOUT_LABELS, [
          "default",
          "singlePage",
          "oneColumn",
          "twoPageLeft",
          "twoColumnLeft",
        ])}
        {selectRow("預設縮放", "zoom", ZOOM_LABELS, [
          "default",
          "fitPage",
          "fitWidth",
          "actual",
        ])}
        {selectRow("導覽面板", "pageMode", PAGE_MODE_LABELS, [
          "useNone",
          "useOutlines",
          "useThumbs",
        ])}
        <InlineRow label="視窗標題顯示">
          <label
            className={`info-inline-box info-inline-box-switch${draft.displayDocTitle !== baseline.displayDocTitle ? " is-dirty" : ""}`}
            title={draft.displayDocTitle ? "顯示文件標題" : "顯示檔名"}
          >
            <input
              type="checkbox"
              role="switch"
              checked={draft.displayDocTitle}
              disabled={saving}
              onChange={(e) => patchDraft({ displayDocTitle: e.target.checked })}
            />
            <span className="info-switch-text">
              {draft.displayDocTitle ? "顯示文件標題" : "顯示檔名"}
            </span>
          </label>
        </InlineRow>

        <GroupTitle>進階設定</GroupTitle>
        <InlineRow label="文件語言" error={errors.lang}>
          <CustomSelect
            value={draft.lang}
            options={
              draft.lang && !LANG_OPTIONS.some((o) => o.value === draft.lang)
                ? [...LANG_OPTIONS, { value: draft.lang, label: draft.lang }]
                : LANG_OPTIONS
            }
            disabled={saving}
            dirty={draft.lang !== baseline.lang}
            hasError={Boolean(errors.lang)}
            ariaLabel="文件語言"
            onChange={(next) => patchDraft({ lang: next })}
          />
        </InlineRow>
        {selectRow("閱讀方向", "direction", DIRECTION_LABELS, ["default", "l2r", "r2l"])}

        <GroupTitle>自訂欄位</GroupTitle>
        {draft.custom.map((prop) => {
          const original = baseline.custom.find((c) => c.id === prop.id);
          const dirty = !original || original.key !== prop.key || original.value !== prop.value;
          const fieldError = errors.custom[prop.id];
          return (
            <div key={prop.id} className="info-item">
              <div className="setting-row info-row">
                <div
                  className={`info-inline-box info-inline-box-key${dirty ? " is-dirty" : ""}${fieldError ? " has-error" : ""}`}
                  title={prop.key || undefined}
                >
                  <input
                    type="text"
                    className="info-inline-input info-inline-input-left"
                    value={prop.key}
                    placeholder="欄位名稱 (Key)"
                    disabled={saving}
                    aria-label="自訂欄位名稱"
                    title={prop.key || undefined}
                    onChange={(e) => patchCustom(prop.id, { key: e.target.value })}
                  />
                </div>
                <div className="info-inline-cell info-inline-custom-right">
                  <div
                    className={`info-inline-box${dirty ? " is-dirty" : ""}`}
                    title={prop.value || undefined}
                  >
                    <input
                      type="text"
                      className="info-inline-input"
                      value={prop.value}
                      placeholder="欄位數值 (Value)"
                      disabled={saving}
                      aria-label="自訂欄位數值"
                      title={prop.value || undefined}
                      onChange={(e) => patchCustom(prop.id, { value: e.target.value })}
                    />
                  </div>
                  <button
                    type="button"
                    className="btn btn-sm btn-danger"
                    disabled={saving}
                    onClick={() => removeCustom(prop.id)}
                  >
                    刪除
                  </button>
                </div>
              </div>
              {fieldError && <div className="info-editor-error">{fieldError}</div>}
            </div>
          );
        })}
        <div className="info-item">
          <div className="setting-row info-row">
            <div className="setting-title">
              {draft.custom.length === 0 ? "尚無自訂欄位" : "新增更多欄位"}
            </div>
            <button
              type="button"
              className="btn btn-sm"
              disabled={saving}
              onClick={() => {
                addCustom();
              }}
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

      <div className="action-bar">
        <span className="meta-text">
          {saving
            ? "正在寫入並驗證..."
            : invalid
              ? "有欄位需要修正才能儲存"
              : hasUnsavedChanges
                ? "有尚未儲存的變更"
                : ""}
        </span>
        <div className="btn-group">
          <button
            className="btn"
            disabled={!hasUnsavedChanges || saving}
            onClick={resetDraft}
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
