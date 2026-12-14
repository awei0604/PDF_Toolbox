import type {
  CustomProperty,
  DateValue,
  MetadataEditPayload,
  PdfInfoResult,
} from "../types";

export type DateMode = "keep" | "auto" | "custom";

export interface DraftCustomProperty extends CustomProperty {
  id: string;
}

/** Editable form state; compared against a baseline snapshot to detect real changes. */
export interface MetadataDraft {
  title: string;
  author: string;
  subject: string;
  keywords: string[];
  creator: string;
  producer: string;
  copyright: string;
  creationMode: Exclude<DateMode, "auto">;
  creationLocal: string;
  creationTz: string;
  modMode: DateMode;
  modLocal: string;
  modTz: string;
  pageLayout: string;
  zoom: string;
  pageMode: string;
  displayDocTitle: boolean;
  lang: string;
  direction: string;
  custom: DraftCustomProperty[];
}

const LANG_PATTERN = /^[A-Za-z]{2,3}(-[A-Za-z0-9]{1,8})*$/;
const KEY_PATTERN = /^[A-Za-z0-9_.-]+$/;
const MAX_KEY_LENGTH = 64;

export function parseKeywords(text: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const part of text.split(/[,，;；]/)) {
    const word = part.trim();
    if (word && !seen.has(word.toLowerCase())) {
      seen.add(word.toLowerCase());
      out.push(word);
    }
  }
  return out;
}

export function draftFromInfo(info: PdfInfoResult): MetadataDraft | null {
  const meta = info.metadata;
  if (info.status !== "ok" || !meta) return null;
  return {
    title: info.title ?? "",
    author: info.author ?? "",
    subject: info.subject ?? "",
    keywords: parseKeywords(meta.keywords),
    creator: info.creator ?? "",
    producer: info.producer ?? "",
    copyright: meta.copyright,
    creationMode: "keep",
    creationLocal: meta.creationDate?.local ?? "",
    creationTz: meta.creationDate?.tz ?? "",
    modMode: "keep",
    modLocal: meta.modDate?.local ?? "",
    modTz: meta.modDate?.tz ?? "",
    pageLayout: meta.pageLayout,
    zoom: meta.zoom,
    pageMode: meta.pageMode,
    displayDocTitle: meta.displayDocTitle,
    lang: meta.lang,
    direction: meta.direction,
    custom: meta.custom.map((c, i) => ({ ...c, id: `existing-${i}` })),
  };
}

/** Stable signature that ignores UI-only ids; equal signatures mean "nothing changed". */
export function draftSignature(draft: MetadataDraft): string {
  return JSON.stringify({
    ...draft,
    custom: draft.custom.map(({ key, value }) => ({ key, value })),
  });
}

export function isDraftDirty(draft: MetadataDraft | null, baseline: MetadataDraft | null): boolean {
  if (!draft || !baseline) return false;
  return draftSignature(draft) !== draftSignature(baseline);
}

export interface DraftErrors {
  lang: string | null;
  creationDate: string | null;
  modDate: string | null;
  /** Error per custom property id. */
  custom: Record<string, string>;
}

export function validateDraft(draft: MetadataDraft, reservedKeys: string[]): DraftErrors {
  const errors: DraftErrors = { lang: null, creationDate: null, modDate: null, custom: {} };

  const lang = draft.lang.trim();
  if (lang && !LANG_PATTERN.test(lang)) {
    errors.lang = "語言代碼格式不正確，例如 zh-TW、en-US、ja-JP。";
  }
  if (draft.creationMode === "custom" && !draft.creationLocal) {
    errors.creationDate = "請選擇建立日期。";
  }
  if (draft.modMode === "custom" && !draft.modLocal) {
    errors.modDate = "請選擇修改日期。";
  }

  const taken = new Map<string, string>();
  const standard = [
    "title",
    "author",
    "subject",
    "keywords",
    "creator",
    "producer",
    "copyright",
    "creationdate",
    "moddate",
    ...reservedKeys.map((k) => k.toLowerCase()),
  ];
  for (const prop of draft.custom) {
    const key = prop.key.trim();
    const lowered = key.toLowerCase();
    if (!key) {
      errors.custom[prop.id] = "欄位名稱不可為空白。";
    } else if (key.length > MAX_KEY_LENGTH) {
      errors.custom[prop.id] = `欄位名稱過長（上限 ${MAX_KEY_LENGTH} 字元）。`;
    } else if (!KEY_PATTERN.test(key)) {
      errors.custom[prop.id] = "欄位名稱只能使用英文字母、數字、底線、連字號與句點。";
    } else if (standard.includes(lowered)) {
      errors.custom[prop.id] = "此名稱與既有的文件屬性重複，請改用其他名稱。";
    } else if (taken.has(lowered)) {
      errors.custom[prop.id] = "欄位名稱重複。";
      errors.custom[taken.get(lowered)!] ??= "欄位名稱重複。";
    } else {
      taken.set(lowered, prop.id);
    }
  }
  return errors;
}

export function hasDraftErrors(errors: DraftErrors): boolean {
  return Boolean(
    errors.lang ||
      errors.creationDate ||
      errors.modDate ||
      Object.keys(errors.custom).length > 0,
  );
}

function pad(n: number): string {
  return String(n).padStart(2, "0");
}

/** Current local time in the same shape the backend and `datetime-local` inputs use. */
export function nowDateValue(): DateValue {
  const d = new Date();
  const offset = -d.getTimezoneOffset();
  const sign = offset >= 0 ? "+" : "-";
  const abs = Math.abs(offset);
  return {
    local: `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`,
    tz: `${sign}${pad(Math.floor(abs / 60))}:${pad(abs % 60)}`,
  };
}

function withSeconds(local: string): string {
  return /T\d{2}:\d{2}$/.test(local) ? `${local}:00` : local;
}

function dateFor(mode: DateMode, local: string, tz: string): DateValue | null {
  if (mode === "keep") return null;
  if (mode === "auto") return nowDateValue();
  // A date picked without an original time zone uses this computer's current offset.
  return { local: withSeconds(local), tz: tz || nowDateValue().tz };
}

export function buildEditPayload(draft: MetadataDraft): MetadataEditPayload {
  return {
    title: draft.title,
    author: draft.author,
    subject: draft.subject,
    keywords: draft.keywords.join(", "),
    creator: draft.creator,
    producer: draft.producer,
    copyright: draft.copyright,
    creationDate: dateFor(draft.creationMode, draft.creationLocal, draft.creationTz),
    modDate: dateFor(draft.modMode, draft.modLocal, draft.modTz),
    pageLayout: draft.pageLayout,
    pageMode: draft.pageMode,
    zoom: draft.zoom,
    displayDocTitle: draft.displayDocTitle,
    lang: draft.lang.trim(),
    direction: draft.direction,
    custom: draft.custom.map(({ key, value }) => ({ key: key.trim(), value })),
  };
}

/** Human-readable date for the value column (matches the read-only format). */
export function describeDate(mode: DateMode, local: string, tz: string): string {
  if (mode === "auto") return "儲存時自動更新";
  if (!local) return "";
  const text = local.replace("T", " ");
  if (!tz) return text;
  return tz === "Z" ? `${text} (UTC)` : `${text} (UTC${tz})`;
}

export const PAGE_LAYOUT_LABELS: Record<string, string> = {
  default: "預設",
  singlePage: "單頁",
  oneColumn: "單頁連續",
  twoPageLeft: "雙頁並排",
  twoColumnLeft: "雙頁連續",
  custom: "保留原有設定",
};

export const ZOOM_LABELS: Record<string, string> = {
  default: "預設",
  fitPage: "符合頁面",
  fitWidth: "符合寬度",
  actual: "實際大小 100%",
  custom: "保留原有設定",
};

export const PAGE_MODE_LABELS: Record<string, string> = {
  useNone: "僅顯示頁面",
  useOutlines: "自動展開書籤",
  useThumbs: "自動展開頁面縮圖",
  custom: "保留原有設定",
};

export const DIRECTION_LABELS: Record<string, string> = {
  default: "預設（未指定）",
  l2r: "由左至右 (L2R)",
  r2l: "由右至左 (R2L)",
};
