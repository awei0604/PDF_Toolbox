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

const PT_PER_MM = 72 / 25.4;

const STANDARD_PAPERS: Array<{ name: string; wMm: number; hMm: number }> = [
  { name: "A3", wMm: 297, hMm: 420 },
  { name: "A4", wMm: 210, hMm: 297 },
  { name: "A5", wMm: 148, hMm: 210 },
  { name: "B5", wMm: 176, hMm: 250 },
  { name: "Letter", wMm: 215.9, hMm: 279.4 },
  { name: "Legal", wMm: 215.9, hMm: 355.6 },
];

/** Describes a page size in points, e.g. `A4 直向 · 210 × 297 mm`. Paper names are matched within 2 mm. */
export function describePageSize(widthPt: number, heightPt: number): string {
  const wMm = widthPt / PT_PER_MM;
  const hMm = heightPt / PT_PER_MM;
  const portrait = hMm >= wMm;
  const short = Math.min(wMm, hMm);
  const long = Math.max(wMm, hMm);
  const paper = STANDARD_PAPERS.find(
    (p) => Math.abs(p.wMm - short) <= 2 && Math.abs(p.hMm - long) <= 2,
  );
  const dims = `${wMm.toFixed(0)} × ${hMm.toFixed(0)} mm`;
  const orientation = Math.abs(wMm - hMm) <= 1 ? "正方形" : portrait ? "直向" : "橫向";
  return paper ? `${paper.name} ${orientation} · ${dims}` : `${orientation} · ${dims}`;
}
