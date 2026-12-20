export type NavPage =
  | "home"
  | "editor"
  | "compress"
  | "merge"
  | "split"
  | "convert"
  | "security"
  | "settings";

export interface EngineStatus {
  id: string;
  name: string;
  available: boolean;
  version: string | null;
  executablePath: string | null;
  license: string;
  bundled: boolean;
  note: string | null;
}

export interface SystemHealthResponse {
  appVersion: string;
  os: string;
  arch: string;
  engines: EngineStatus[];
}

export interface TempDirStats {
  path: string;
  fileCount: number;
  totalBytes: number;
}

export interface PdfFileMeta {
  path: string;
  name: string;
  sizeBytes: number;
  pageCount: number | null;
  encrypted: boolean;
  error: string | null;
}

export type CompressionModeKey =
  | "structureOnly"
  | "light"
  | "standard"
  | "strong"
  | "custom";

export type CompressionModePayload =
  | { mode: "structureOnly" }
  | { mode: "light" }
  | { mode: "standard" }
  | { mode: "strong" }
  | { mode: "custom"; dpi: number; jpegQuality: number };

export type FileJobStatus =
  | "ready"
  | "invalid"
  | "processing"
  | "success"
  | "error"
  | "cancelled";

export interface CompressionFileItem {
  id: string;
  path: string;
  name: string;
  sizeBytes: number;
  pageCount: number | null;
  encrypted: boolean;
  status: FileJobStatus;
  stage: string | null;
  outputBytes: number | null;
  savedBytes: number | null;
  savedPercent: number | null;
  reduced: boolean | null;
  outputPath: string | null;
  error: string | null;
}

export interface CompressionProgressEvent {
  batchId: string;
  itemId: string;
  status: FileJobStatus;
  stage: string | null;
  originalBytes: number;
  outputBytes: number | null;
  savedBytes: number | null;
  savedPercent: number | null;
  reduced: boolean | null;
  outputPath: string | null;
  error: string | null;
}

export interface BatchFinishedEvent {
  batchId: string;
  cancelled: boolean;
}

/* Merge */
export interface MergeFileItem {
  id: string;
  path: string;
  name: string;
  sizeBytes: number;
  pageCount: number | null;
  error: string | null;
}

export interface MergeFinishedEvent {
  jobId: string;
  status: "success" | "error" | "cancelled";
  outputPath: string | null;
  pageCount: number | null;
  sizeBytes: number | null;
  error: string | null;
}

export interface MergeResultSummary {
  outputPath: string;
  pageCount: number;
  sizeBytes: number;
}

/* Split */
export type SplitModeKey = "eachPage" | "ranges" | "everyNPages" | "extractPages";

export type SplitModePayload =
  | { mode: "eachPage" }
  | { mode: "ranges"; spec: string }
  | { mode: "everyNPages"; every: number }
  | { mode: "extractPages"; spec: string };

export interface SplitProgressEvent {
  jobId: string;
  completed: number;
  total: number;
  currentLabel: string;
}

export interface SplitOutputItem {
  label: string;
  outputPath: string | null;
  fileName: string | null;
  pageCount: number | null;
  sizeBytes: number | null;
  error: string | null;
}

export interface SplitFinishedEvent {
  jobId: string;
  cancelled: boolean;
  outputs: SplitOutputItem[];
  error: string | null;
}

/* Page Management & Preview */
export interface PreviewDocMeta {
  docId: string;
  path: string;
  name: string;
  sizeBytes: number;
  pageCount: number;
}

export type RotationAngle = 0 | 90 | 180 | 270;

export interface ManagedPageItem {
  id: string;
  docId: string;
  sourcePath: string;
  sourceName: string;
  sourcePage: number;
  rotationDelta: RotationAngle;
  isExternal: boolean;
}

export interface PageComposeFinishedEvent {
  jobId: string;
  status: "success" | "error" | "cancelled";
  outputPath: string | null;
  pageCount: number | null;
  sizeBytes: number | null;
  error: string | null;
}

export interface PageComposeResultSummary {
  outputPath: string;
  pageCount: number;
  sizeBytes: number;
}

/* Format Conversion (Phase 4) */
export type ConvertTabKey = "pdfToImages" | "imagesToPdf" | "pdfToTxt" | "officeToPdf";
export type ImageOutputFormat = "png" | "jpg";
export type ImagePdfPageLayout = "a4Auto" | "a4Portrait" | "a4Landscape" | "fitImage";

export interface ImageFileMeta {
  path: string;
  name: string;
  sizeBytes: number;
  widthPx: number | null;
  heightPx: number | null;
  format: string | null;
  error: string | null;
}

export interface ConvertImageItem extends ImageFileMeta {
  id: string;
}

export interface SavedConvertFile {
  fileName: string;
  outputPath: string;
  sizeBytes: number;
  widthPx: number | null;
  heightPx: number | null;
}

export interface ImagesToPdfProgressEvent {
  jobId: string;
  completed: number;
  total: number;
}

export interface ImagesToPdfFinishedEvent {
  jobId: string;
  status: "success" | "error" | "cancelled";
  outputPath: string | null;
  pageCount: number | null;
  sizeBytes: number | null;
  error: string | null;
}

/* Recent History */
export interface RecentTaskRecord {
  id: string;
  timestamp: string;
  tool: "compress" | "merge" | "split" | "pages" | "convert" | "security";
  fileName: string;
  originalBytes?: number;
  outputBytes?: number;
  reduced?: boolean;
  detail?: string;
  outputPath: string;
}

/* PDF Security & Document Info (Phase 5) */
export type PdfInfoStatus = "ok" | "needsPassword" | "wrongPassword" | "error";

export interface PageSizeGroup {
  widthPt: number;
  heightPt: number;
  count: number;
  firstPage: number;
}

export interface PermissionsInfo {
  printHigh: boolean;
  printLow: boolean;
  extract: boolean;
  modify: boolean;
  modifyAnnotations: boolean;
  modifyForms: boolean;
  modifyAssembly: boolean;
  modifyOther: boolean;
  accessibility: boolean;
}

export interface EncryptionInfo {
  encrypted: boolean;
  bits: number | null;
  method: string | null;
  revision: number | null;
  ownerPasswordMatched: boolean;
  userPasswordMatched: boolean;
  permissions: PermissionsInfo | null;
}

export interface PdfInfoResult {
  path: string;
  fileName: string;
  sizeBytes: number;
  status: PdfInfoStatus;
  error: string | null;
  pageCount: number | null;
  pageSizes: PageSizeGroup[];
  pdfVersion: string | null;
  title: string | null;
  author: string | null;
  subject: string | null;
  creator: string | null;
  producer: string | null;
  creationDate: string | null;
  modificationDate: string | null;
  encryption: EncryptionInfo | null;
  metadata: EditableMetadata | null;
}

export type PrintPermission = "none" | "low" | "full";

export interface EncryptPermissions {
  print: PrintPermission;
  extract: boolean;
  modify: boolean;
  annotate: boolean;
  assemble: boolean;
}

export type SecurityTab = "info" | "encrypt" | "decrypt";

export interface SecurityFinishedEvent {
  jobId: string;
  action: "encrypt" | "decrypt";
  status: "success" | "error" | "cancelled";
  outputPath: string | null;
  pageCount: number | null;
  sizeBytes: number | null;
  errorKind: "needsPassword" | "wrongPassword" | "restricted" | "notEncrypted" | "other" | null;
  error: string | null;
}

export interface DateValue {
  /** `YYYY-MM-DDTHH:mm:ss` local wall-clock time. */
  local: string;
  /** `""`, `Z`, or `+HH:MM` / `-HH:MM`. */
  tz: string;
}

export interface CustomProperty {
  key: string;
  value: string;
}

export interface EditableMetadata {
  keywords: string;
  copyright: string;
  creationDate: DateValue | null;
  modDate: DateValue | null;
  pageLayout: string;
  pageMode: string;
  zoom: string;
  displayDocTitle: boolean;
  lang: string;
  direction: string;
  custom: CustomProperty[];
  reservedKeys: string[];
  hasXmp: boolean;
}

export interface MetadataEditPayload {
  title: string;
  author: string;
  subject: string;
  keywords: string;
  creator: string;
  producer: string;
  copyright: string;
  creationDate: DateValue | null;
  modDate: DateValue | null;
  pageLayout: string;
  pageMode: string;
  zoom: string;
  displayDocTitle: boolean;
  lang: string;
  direction: string;
  custom: CustomProperty[];
}

/* Office (Word / PowerPoint) -> PDF */
export type OfficeErrorCategory =
  | "environment"
  | "engine"
  | "document"
  | "output"
  | "cancelled";

export interface OfficeFileMeta {
  path: string;
  name: string;
  sizeBytes: number;
  docKind: "word" | "powerpoint" | null;
  error: string | null;
  errorCategory: OfficeErrorCategory | null;
  suggestion: string | null;
}

export interface OfficeConvertItem {
  id: string;
  path: string;
  name: string;
  sizeBytes: number;
  docKind: "word" | "powerpoint" | null;
  status: FileJobStatus;
  stage: string | null;
  outputPath: string | null;
  outputBytes: number | null;
  pageCount: number | null;
  errorCategory: OfficeErrorCategory | null;
  error: string | null;
  suggestion: string | null;
}

export interface OfficeConvertProgressEvent {
  batchId: string;
  itemId: string;
  status: "processing" | "success" | "error" | "cancelled";
  stage: string | null;
  outputPath: string | null;
  outputBytes: number | null;
  pageCount: number | null;
  errorCategory: OfficeErrorCategory | null;
  error: string | null;
  suggestion: string | null;
}

export interface OfficeConvertBatchFinishedEvent {
  batchId: string;
  cancelled: boolean;
  succeeded: number;
  failed: number;
  skipped: number;
}