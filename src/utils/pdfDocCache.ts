import * as pdfjsLib from "pdfjs-dist";
import type { PDFDocumentLoadingTask, PDFDocumentProxy } from "pdfjs-dist";
import pdfWorkerUrl from "pdfjs-dist/build/pdf.worker.min.mjs?url";

pdfjsLib.GlobalWorkerOptions.workerSrc = pdfWorkerUrl;

const RANGE_CHUNK_SIZE = 65536;

function buildPreviewUrl(docId: string): string {
  // On Windows WebView2, custom Tauri URI schemes resolve via http://<scheme>.localhost/<path>.
  const isWindows = navigator.userAgent.toLowerCase().includes("windows");
  return isWindows
    ? `http://pdfpreview.localhost/${encodeURIComponent(docId)}`
    : `pdfpreview://localhost/${encodeURIComponent(docId)}`;
}

async function fetchByteSlice(
  url: string,
  begin: number,
  inclusiveEnd: number,
  signal: AbortSignal,
): Promise<Uint8Array> {
  const res = await fetch(url, {
    headers: { Range: `bytes=${begin}-${inclusiveEnd}` },
    signal,
  });
  if (!res.ok) {
    throw new Error(`讀取預覽資料失敗（HTTP ${res.status}）`);
  }
  const buffer = await res.arrayBuffer();
  return new Uint8Array(buffer);
}

class TauriPdfRangeTransport extends pdfjsLib.PDFDataRangeTransport {
  private url: string;
  private controller = new AbortController();

  constructor(url: string, totalLength: number, initialChunk: Uint8Array) {
    super(totalLength, initialChunk, initialChunk.byteLength >= totalLength);
    this.url = url;
  }

  override requestDataRange(begin: number, end: number): void {
    if (begin >= this.length) return;
    const inclusiveEnd = Math.min(this.length - 1, Math.max(begin, end - 1));
    void fetchByteSlice(this.url, begin, inclusiveEnd, this.controller.signal)
      .then((chunk) => {
        if (!this.controller.signal.aborted) {
          this.onDataRange(begin, chunk);
        }
      })
      .catch(() => {
        // Ignore aborted range requests when closing document.
      });
  }

  override abort(): void {
    this.controller.abort();
    super.abort();
  }
}

interface CachedEntry {
  abortInit: AbortController;
  task: PDFDocumentLoadingTask | null;
  transport: TauriPdfRangeTransport | null;
  promise: Promise<PDFDocumentProxy>;
  released: boolean;
}

const docCache = new Map<string, CachedEntry>();

export function acquirePdfDocument(
  docId: string,
  sizeBytes: number,
): Promise<PDFDocumentProxy> {
  const existing = docCache.get(docId);
  if (existing && !existing.released) {
    return existing.promise;
  }

  const abortInit = new AbortController();
  const entry: CachedEntry = {
    abortInit,
    task: null,
    transport: null,
    promise: Promise.resolve(null as unknown as PDFDocumentProxy),
    released: false,
  };

  entry.promise = (async () => {
    const url = buildPreviewUrl(docId);
    const firstEnd = Math.min(sizeBytes - 1, RANGE_CHUNK_SIZE - 1);
    const initialChunk = await fetchByteSlice(
      url,
      0,
      Math.max(0, firstEnd),
      abortInit.signal,
    );

    if (entry.released) {
      throw new Error("Document cancelled during load");
    }

    const transport = new TauriPdfRangeTransport(url, sizeBytes, initialChunk);
    const task = pdfjsLib.getDocument({
      range: transport,
      length: sizeBytes,
      rangeChunkSize: RANGE_CHUNK_SIZE,
      disableStream: true,
      disableAutoFetch: true,
    });

    entry.transport = transport;
    entry.task = task;

    try {
      const doc = await task.promise;
      if (entry.released) {
        transport.abort();
        await task.destroy().catch(() => {});
        throw new Error("Document cancelled during load");
      }
      return doc;
    } catch (err) {
      if (docCache.get(docId) === entry) {
        docCache.delete(docId);
      }
      transport.abort();
      throw err;
    }
  })().catch((err) => {
    if (docCache.get(docId) === entry) {
      docCache.delete(docId);
    }
    throw err;
  });

  // Register synchronously BEFORE any await so concurrent callers share one single task.
  docCache.set(docId, entry);
  return entry.promise;
}

export async function releasePdfDocument(docId: string): Promise<void> {
  const entry = docCache.get(docId);
  if (!entry) return;
  docCache.delete(docId);
  entry.released = true;
  entry.abortInit.abort();
  entry.transport?.abort();
  if (entry.task) {
    try {
      await entry.task.destroy();
    } catch {
      // Ignore destroy errors during teardown.
    }
  }
}

export async function releaseAllPdfDocuments(): Promise<void> {
  const ids = Array.from(docCache.keys());
  await Promise.all(ids.map((id) => releasePdfDocument(id)));
}

/* Concurrency-limited queue for thumbnail rendering so large PDFs stay responsive */
const MAX_CONCURRENT_THUMBNAILS = 2;
let activeThumbnailJobs = 0;
const pendingThumbnailQueue: Array<() => void> = [];

function pumpThumbnailQueue() {
  while (
    activeThumbnailJobs < MAX_CONCURRENT_THUMBNAILS &&
    pendingThumbnailQueue.length > 0
  ) {
    const next = pendingThumbnailQueue.shift();
    if (next) {
      activeThumbnailJobs += 1;
      next();
    }
  }
}

export function scheduleThumbnailRender(
  job: () => Promise<void>,
): () => void {
  let cancelled = false;

  const runner = () => {
    if (cancelled) {
      activeThumbnailJobs = Math.max(0, activeThumbnailJobs - 1);
      pumpThumbnailQueue();
      return;
    }
    void job().finally(() => {
      activeThumbnailJobs = Math.max(0, activeThumbnailJobs - 1);
      pumpThumbnailQueue();
    });
  };

  pendingThumbnailQueue.push(runner);
  pumpThumbnailQueue();

  return () => {
    cancelled = true;
    const idx = pendingThumbnailQueue.indexOf(runner);
    if (idx !== -1) {
      pendingThumbnailQueue.splice(idx, 1);
    }
  };
}
