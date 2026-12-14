export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "0 B";
  if (bytes < 1024) return `${bytes} B`;
  const kb = bytes / 1024;
  if (kb < 1024) return `${kb.toFixed(1)} KB`;
  const mb = kb / 1024;
  if (mb < 1024) return `${mb.toFixed(2)} MB`;
  return `${(mb / 1024).toFixed(2)} GB`;
}

export function formatSavedSummary(
  savedBytes: number | null,
  savedPercent: number | null,
  reduced: boolean | null,
): string {
  if (savedBytes === null || savedPercent === null || reduced === null) {
    return "—";
  }
  if (!reduced) {
    if (savedBytes === 0) {
      return "檔案大小未變動";
    }
    return `檔案未縮小（+${formatBytes(Math.abs(savedBytes))}）`;
  }
  return `節省 ${formatBytes(savedBytes)}（${savedPercent.toFixed(1)}%）`;
}

export function formatShortTime(iso: string): string {
  try {
    const date = new Date(iso);
    return date.toLocaleString("zh-TW", {
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return iso;
  }
}
