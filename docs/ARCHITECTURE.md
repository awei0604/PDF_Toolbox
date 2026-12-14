# PDF Toolbox 技術架構說明

## 1. 系統總覽

PDF Toolbox 為一款本機優先（Local-First）的 Windows 10 / 11 x64 桌面應用程式，採用 **Tauri 2 + Rust + React + TypeScript + Vite** 建置。

```text
+-------------------------------------------------------------------+
| Frontend (WebView2 / React + TypeScript + Vite)                   |
| - 應用程式介面、狀態管理、PDF.js 本機預覽與頁面渲染                 |
+---------------------------------+---------------------------------+
                                  | Tauri IPC (invoke)
+---------------------------------v---------------------------------+
| Backend (Rust / Tauri 2)                                          |
| - 指令路由 (commands/)                                            |
| - 任務生命週期與取消控制 (CancellationToken)                       |
| - 安全路徑與暫存檔管理                                             |
+---------------------------------+---------------------------------+
                                  | Engine Adapter 邊界
          +-----------------------+-----------------------+
          v                                               v
+-----------------------+                       +-----------------------+
| QpdfAdapter           |                       | GhostscriptAdapter    |
| (核心結構引擎)         |                       | (可選外部引擎)         |
| - qpdf.exe (Apache-2) |                       | - gswin64c.exe (未打包) |
+-----------------------+                       +-----------------------+
```

## 2. 技術堆疊與責任劃分

| 層級 | 技術選型 | 責任範圍 |
| :--- | :--- | :--- |
| 桌面容器 | Tauri 2 | Windows 視窗管理、本機 IPC、WebView2 整合與打包 |
| 後端核心 | Rust (`tokio`, `thiserror`, `serde`) | 檔案安全、背景任務執行、外部程序啟動與取消控制 |
| 前端介面 | React + TypeScript + Vite | 使用者介面、設計系統與本機狀態管理 |
| 預覽引擎 | PDF.js (`pdfjs-dist`) | 頁面渲染、`PDF → PNG / JPG` 逐頁 Canvas 匯出、`PDF → TXT` 內嵌文字層擷取（不負責寫入編輯） |
| 結構引擎 | qpdf (`qpdf.exe` 12.4.3) | PDF 結構檢查、無損結構最佳化、合併、分割、頁面操作與加密 |
| 內建圖片引擎 | `NativePdfImageAdapter` & `convert` (`lopdf` + `image` + `flate2`) | 內嵌圖片 CTM 解析與 DPI 降採樣壓縮，以及 `PNG / JPG → PDF`（支援 A4 自動直橫向／固定方向／依原圖尺寸、透明通道白底合成與無損 FlateDecode / DCTDecode 封裝） |
| 外部重製引擎 | Ghostscript（可選） | 若使用者本機已安裝則可作為替代圖片重製引擎；因 AGPL 授權不納入發行包 |

## 3. Engine Adapter 設計原則

所有外部 PDF 引擎均透過 `src-tauri/src/engines/mod.rs` 中的 `PdfEngineAdapter` 介面與 UI 及業務邏輯隔離：

- **輸入與輸出強型別化**：每個引擎定義專屬 `Input` 與 `Output` 型別。
- **統一錯誤模型 (`EngineError`)**：涵蓋執行檔缺失、版本不符、啟動失敗、非預期結束碼、任務取消與無效路徑。
- **版本需求 (`VersionRequirement`)**：啟動前驗證引擎最低版本（如 qpdf >= 11.0.0）。
- **取消能力 (`CancellationToken`)**：支援非同步取消並透過 `kill_on_drop(true)` 與 `child.kill()` 回收子程序。
- **非阻塞管道讀取**：子程序等待 (`child.wait()`) 與 `stdout`／`stderr` 管道讀取透過 `tokio::join!` 並行執行，避免大型輸出塞滿作業系統匿名管道緩衝區而造成死結。
- **安全執行**：一律使用 `tokio::process::Command` 搭配 `OsString` 參數陣列與 `CREATE_NO_WINDOW`，禁止拼接 Shell 指令。

## 4. 前端狀態與非同步任務協定

- **模組化狀態管理 (`src/store/`)**：
  - `useAppStore`：導覽狀態、引擎健康檢查、持久化偏好設定與本機最近任務紀錄。
  - `useCompressStore`、`useMergeStore`、`useSplitStore`、`usePageManageStore`、`useConvertStore`：各功能獨立工作區狀態，避免單一全域 Store 膨脹。
- **無競態任務識別**：前端啟動背景任務前先行產生 `jobId`／`batchId` 並寫入執行狀態，再傳遞予 Rust `TaskRegistry` 註冊，確保極速完成的背景事件不會早於 `invoke` 回傳而被漏接；所有背景任務統一由 `cancel_task` 取消。
- **本機大型 PDF 分段預覽協定 (`pdfpreview://`)**：
  - 僅經使用者選取並由 `PreviewRegistry` 授權之白名單 UUID 可透過 `pdfpreview` 自訂協定讀取，杜絕任意路徑存取。
  - 支援 HTTP `Range: bytes=start-end`（`206 Partial Content`），前端透過 `PDFDataRangeTransport` 每次僅讀取 64 KB 區段，搭配 `IntersectionObserver` 與雙執行緒併發上限渲染縮圖，開啟大型多頁 PDF 時不會一次將整份文件或高解析度頁面載入記憶體。

## 5. 檔案與處理安全規範

- 原始檔案預設只讀，不直接覆寫來源檔案。
- 正式輸出前先寫入受控暫存檔，經 `qpdf --check`（及合併／分割頁數核對）驗證成功後再移至目標位置；失敗或取消時清理暫存檔。
- 啟用嚴格本機 WebView2 `Content-Security-Policy`（僅允許 `'self'`、Tauri IPC 與本機 PDF.js Worker），阻絕任何外部網路連線。
- 密碼與敏感參數不寫入日誌或持久化設定。

### 5.1 密碼處理（Phase 5）

- 密碼僅存在於前端記憶體（Zustand store，不使用 `localStorage`／最近任務紀錄），關閉檔案時清除；成功後立即清除新設定的密碼欄位。
- 後端以 `Secret` 型別承載密碼（`Debug` 輸出固定為 `Secret(***)`），並透過 qpdf 的 `@-`（stdin 參數檔）傳遞，密碼不會出現在命令列、行程清單、日誌或錯誤訊息。
- 加密固定使用 AES-256（R=6），不提供 40／128 位元弱加密選項。
- 權限遵循：qpdf 以使用者密碼開啟受限文件時仍能輸出解密副本，因此後端在「變更加密／移除密碼」前先讀取 `encrypt.ownerpasswordmatched` 與 `capabilities`；若文件設有限制且未提供擁有者密碼，一律拒絕（`restricted`），不繞過文件權限。
- 輸出驗證：加密後以所設密碼執行 `--check`、核對頁數與 AES-256，並確認「未輸入密碼時無法開啟」；移除密碼後確認輸出未加密且頁數一致。全部通過才會從暫存檔移至目標位置。
- 文件資訊（頁數、頁面尺寸、作者、標題、建立時間、加密狀態與權限）取自 `qpdf --json=2`，頁面尺寸套用繼承的 `MediaBox`／`CropBox` 與 `Rotate`，皆由實際檔案計算。
