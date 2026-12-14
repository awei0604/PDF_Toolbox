import type { SplitModeKey } from "../types";

export interface SplitValidationResult {
  valid: boolean;
  outputFileCount: number;
  totalOutputPages: number;
  error: string | null;
}

function parseSingleRangeToken(
  token: string,
  totalPages: number,
): { start: number; end: number } | { error: string } {
  const trimmed = token.trim();
  if (!trimmed) {
    return { error: "頁碼範圍不可包含空白項目。" };
  }

  const dashParts = trimmed.split("-");
  if (dashParts.length > 2) {
    return { error: `頁碼格式錯誤：「${trimmed}」。請使用如 1-3 的格式。` };
  }

  if (dashParts.length === 2) {
    const [leftRaw, rightRaw] = dashParts;
    const left = leftRaw.trim();
    const right = rightRaw.trim();
    if (!/^\d+$/.test(left) || !/^\d+$/.test(right)) {
      return { error: `頁碼格式錯誤：「${trimmed}」。請輸入正整數範圍。` };
    }
    const start = Number(left);
    const end = Number(right);
    const err = checkBounds(start, end, totalPages, trimmed);
    if (err) return { error: err };
    return { start, end };
  }

  if (!/^\d+$/.test(trimmed)) {
    return { error: `無效的頁碼：「${trimmed}」。請輸入正整數。` };
  }
  const page = Number(trimmed);
  const err = checkBounds(page, page, totalPages, trimmed);
  if (err) return { error: err };
  return { start: page, end: page };
}

function checkBounds(
  start: number,
  end: number,
  totalPages: number,
  raw: string,
): string | null {
  if (start < 1 || end < 1) {
    return `頁碼必須從 1 開始：「${raw}」。`;
  }
  if (start > totalPages || end > totalPages) {
    return `頁碼「${raw}」超出文件總頁數 ${totalPages} 頁。`;
  }
  if (start > end) {
    return `起始頁碼不可大於結束頁碼：「${raw}」。`;
  }
  return null;
}

export function validateSplitInput(
  mode: SplitModeKey,
  totalPages: number,
  rangeSpec: string,
  extractSpec: string,
  everyN: number,
): SplitValidationResult {
  if (totalPages <= 0) {
    return {
      valid: false,
      outputFileCount: 0,
      totalOutputPages: 0,
      error: "無法取得文件頁數。",
    };
  }

  if (mode === "eachPage") {
    return {
      valid: true,
      outputFileCount: totalPages,
      totalOutputPages: totalPages,
      error: null,
    };
  }

  if (mode === "everyNPages") {
    if (!Number.isInteger(everyN) || everyN < 1) {
      return {
        valid: false,
        outputFileCount: 0,
        totalOutputPages: 0,
        error: "每份頁數必須為至少 1 的正整數。",
      };
    }
    return {
      valid: true,
      outputFileCount: Math.ceil(totalPages / everyN),
      totalOutputPages: totalPages,
      error: null,
    };
  }

  const rawSpec = mode === "ranges" ? rangeSpec : extractSpec;
  const trimmed = rawSpec.trim();
  if (!trimmed) {
    return {
      valid: false,
      outputFileCount: 0,
      totalOutputPages: 0,
      error:
        mode === "ranges"
          ? "請輸入頁碼範圍，例如 1-3, 4-6。"
          : "請輸入要擷取的頁碼，例如 1, 3, 5-7。",
    };
  }

  const tokens = trimmed.split(/[,;，；\n]/);
  let totalOutPages = 0;

  for (const tok of tokens) {
    const parsed = parseSingleRangeToken(tok, totalPages);
    if ("error" in parsed) {
      return {
        valid: false,
        outputFileCount: 0,
        totalOutputPages: 0,
        error: parsed.error,
      };
    }
    totalOutPages += parsed.end - parsed.start + 1;
  }

  return {
    valid: true,
    outputFileCount: mode === "ranges" ? tokens.length : 1,
    totalOutputPages: totalOutPages,
    error: null,
  };
}

/**
 * Expands a page specification such as `"1, 3-5"` into an ordered array `[1, 3, 4, 5]`.
 */
export function expandPageSpecToNumbers(
  spec: string,
  totalPages: number,
): { pages: number[]; error: string | null } {
  const trimmed = spec.trim();
  if (!trimmed) {
    return { pages: [], error: "請輸入要插入的頁碼，例如 1-3 或 1, 4。" };
  }

  const tokens = trimmed.split(/[,;，；\n]/);
  const pages: number[] = [];

  for (const tok of tokens) {
    const parsed = parseSingleRangeToken(tok, totalPages);
    if ("error" in parsed) {
      return { pages: [], error: parsed.error };
    }
    for (let p = parsed.start; p <= parsed.end; p += 1) {
      pages.push(p);
    }
  }

  return { pages, error: null };
}
