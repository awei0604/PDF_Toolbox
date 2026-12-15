# 第三方套件與引擎授權紀錄

本文件記錄 PDF Toolbox 所使用之第三方程式庫、執行檔與工具之官方來源、版本與授權條款。

## 1. 外部 PDF 引擎

| 元件 | 版本 | 官方來源 | 授權條款 | 打包與散布策略 |
| :--- | :--- | :--- | :--- | :--- |
| **qpdf** | 12.4.3 (`msvc64`) | https://github.com/qpdf/qpdf/releases | **Apache License 2.0** | 可隨應用程式打包散布；須保留 `LICENSE` 與版權聲明。 |
| **Ghostscript** | 10.x（未打包） | https://www.ghostscript.com/ | **GNU AGPLv3 / Artifex Commercial** | **目前不納入發行包**。若需閉源商業散布且納入發行包，須另行取得 Artifex 商業授權；目前僅作為偵測使用者本機安裝之可選外部引擎。 |

### qpdf 版權聲明摘要

```text
Copyright (c) 2005-2021 Jay Berkenbilt
Copyright (c) 2022-2026 Jay Berkenbilt and Manfred Holger
Licensed under the Apache License, Version 2.0.
```

## 2. 前端相依套件 (`package.json`)

| 套件 | 版本範圍 | 授權條款 | 用途 |
| :--- | :--- | :--- | :--- |
| `pdfjs-dist` | `^5.0.0` | **Apache-2.0** | PDF 頁面預覽與渲染 |
| `react` / `react-dom` | `^19.0.0` | **MIT** | 使用者介面框架 |
| `zustand` | `^5.0.0` | **MIT** | 跨頁面共享任務與設定狀態 |
| `@tauri-apps/api` | `^2.0.0` | **MIT OR Apache-2.0** | 前端呼叫 Rust IPC 指令 |
| `@tauri-apps/plugin-dialog` | `^2.0.0` | **MIT OR Apache-2.0** | 原生檔案與資料夾選取對話框 |
| `@tauri-apps/cli` | `^2.0.0` | **MIT OR Apache-2.0** | Tauri 建置與開發工具 |
| `vite` / `@vitejs/plugin-react` | `^6.0.0` / `^4.3.4` | **MIT** | 前端建置工具 |
| `typescript` | `^5.7.2` | **Apache-2.0** | 型別檢查 |

## 3. 後端相依套件 (`src-tauri/Cargo.toml`)

| Crate | 版本 | 授權條款 | 用途 |
| :--- | :--- | :--- | :--- |
| `tauri` / `tauri-build` | `2` | **MIT OR Apache-2.0** | 桌面應用程式框架 |
| `tauri-plugin-dialog` | `2` | **MIT OR Apache-2.0** | 原生 Windows 檔案選取對話框 |
| `serde` / `serde_json` | `1` | **MIT OR Apache-2.0** | IPC 資料序列化 |
| `thiserror` | `2` | **MIT OR Apache-2.0** | 結構化錯誤型別 |
| `tokio` | `1` | **MIT** | 非同步子程序管理與取消控制 |
| `uuid` | `1` | **MIT OR Apache-2.0** | 批次任務與暫存檔唯一識別碼 |
| `lopdf` | `0.34` | **MIT** | PDF 物件樹與內嵌圖片串流解析與寫入 |
| `image` | `0.25` | **MIT OR Apache-2.0** | PNG / JPEG 解碼、DPI 降採樣縮放與圖片轉 PDF |
| `flate2` | `1.1` | **MIT OR Apache-2.0** | PNG 轉 PDF 無損 Flate 串流壓縮 |
| `base64` | `0.23` | **MIT OR Apache-2.0** | 頁面渲染圖片 IPC 二進位傳輸解碼 |

## 4. 授權合規備忘

1. 正式發行 Windows 安裝包已隨附根目錄 [THIRD_PARTY_NOTICES.txt](../THIRD_PARTY_NOTICES.txt)，包含 Apache-2.0 與 MIT 相關版權聲明文件。
2. `tools/qpdf/qpdf-12.4.3-msvc64` 目錄內含 MSVC Runtime DLL（`vcruntime140.dll`、`msvcp140.dll` 等），為官方 `qpdf-12.4.3-msvc64.zip` 發行壓縮檔內建之相依檔案。
3. 未取得明確商業授權前，禁止將 Ghostscript 二進位檔納入發行安裝包。
