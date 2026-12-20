import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";

const RELEASES_PAGE_URL =
  "https://github.com/awei0604/PDF_Toolbox/releases/latest";

type UpdateStatus = "idle" | "downloading" | "installing" | "error";

export default function UpdateModal() {
  const [update, setUpdate] = useState<Update | null>(null);
  const [status, setStatus] = useState<UpdateStatus>("idle");
  const [downloadedBytes, setDownloadedBytes] = useState(0);
  const [totalBytes, setTotalBytes] = useState<number | null>(null);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const updateRef = useRef<Update | null>(null);

  useEffect(() => {
    let cancelled = false;

    async function checkForUpdate() {
      try {
        const result = await check();
        if (cancelled) {
          if (result) {
            await result.close().catch(() => {});
          }
          return;
        }
        if (result) {
          updateRef.current = result;
          setUpdate(result);
        }
      } catch {
        // Silently ignore offline, network, or missing latest.json errors at startup.
      }
    }

    void checkForUpdate();

    return () => {
      cancelled = true;
      const pending = updateRef.current;
      updateRef.current = null;
      if (pending) {
        void pending.close().catch(() => {});
      }
    };
  }, []);

  if (!update) return null;

  const isBusy = status === "downloading" || status === "installing";
  const progressPercent =
    totalBytes && totalBytes > 0
      ? Math.min(100, Math.round((downloadedBytes / totalBytes) * 100))
      : null;

  function handleDismiss() {
    if (isBusy) return;
    const current = updateRef.current;
    updateRef.current = null;
    setUpdate(null);
    if (current) {
      void current.close().catch(() => {});
    }
  }

  async function handleInstallUpdate() {
    if (!update || isBusy) return;
    setErrorMessage(null);
    setDownloadedBytes(0);
    setTotalBytes(null);
    setStatus("downloading");

    try {
      await update.downloadAndInstall((event) => {
        switch (event.event) {
          case "Started":
            setTotalBytes(event.data.contentLength ?? null);
            setDownloadedBytes(0);
            break;
          case "Progress":
            setDownloadedBytes((prev) => prev + event.data.chunkLength);
            break;
          case "Finished":
            setStatus("installing");
            break;
        }
      });

      setStatus("installing");
      await relaunch();
    } catch (err) {
      setStatus("error");
      setErrorMessage(
        err instanceof Error ? err.message : String(err),
      );
    }
  }

  async function handleOpenReleasesPage() {
    setErrorMessage(null);
    try {
      await invoke("open_external_url", { url: RELEASES_PAGE_URL });
    } catch (err) {
      setErrorMessage(String(err));
    }
  }

  function formatVersion(v: string): string {
    return v.trim().replace(/^[vV]/, "");
  }

  return (
    <div
      className="modal-backdrop"
      role="presentation"
      onClick={handleDismiss}
    >
      <div
        className="modal-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="update-modal-title"
        aria-describedby="update-modal-desc"
        onClick={(e) => e.stopPropagation()}
      >
        <h2 id="update-modal-title" className="modal-title">
          有新版本，請問要更新嗎？
        </h2>
        <p id="update-modal-desc" className="modal-body">
          最新版本：<strong>v{formatVersion(update.version)}</strong>
          （目前版本：v{formatVersion(update.currentVersion)}）
        </p>

        {update.body && (
          <pre
            style={{
              maxHeight: 180,
              overflowY: "auto",
              whiteSpace: "pre-wrap",
              wordBreak: "break-word",
              background: "#f8fafc",
              border: "1px solid #e2e8f0",
              borderRadius: 4,
              padding: "8px 10px",
              fontSize: 12,
              lineHeight: 1.5,
              margin: "0 0 12px 0",
              fontFamily: "inherit",
            }}
          >
            {update.body.trim()}
          </pre>
        )}

        {isBusy && (
          <div style={{ marginBottom: 12 }}>
            <p className="modal-body" style={{ marginBottom: 6 }}>
              {status === "installing"
                ? "正在安裝更新並重新啟動，請稍候..."
                : progressPercent !== null
                  ? `正在下載更新... ${progressPercent}%`
                  : "正在下載更新..."}
            </p>
            <div
              style={{
                width: "100%",
                height: 8,
                background: "#e2e8f0",
                borderRadius: 4,
                overflow: "hidden",
              }}
            >
              <div
                style={{
                  width:
                    status === "installing"
                      ? "100%"
                      : progressPercent !== null
                        ? `${progressPercent}%`
                        : "40%",
                  height: "100%",
                  background: "#2563eb",
                  transition: "width 0.2s ease",
                }}
              />
            </div>
          </div>
        )}

        {errorMessage && (
          <p className="modal-body" style={{ color: "#b91c1c" }}>
            更新失敗：{errorMessage}
          </p>
        )}

        <div className="modal-actions">
          <button
            type="button"
            className="btn btn-primary"
            disabled={isBusy}
            onClick={() => void handleInstallUpdate()}
          >
            {isBusy ? "更新中..." : "立即更新並重啟"}
          </button>
          <button
            type="button"
            className="btn"
            disabled={isBusy}
            onClick={() => void handleOpenReleasesPage()}
          >
            查看更新頁面
          </button>
          <button
            type="button"
            className="btn"
            disabled={isBusy}
            onClick={handleDismiss}
          >
            稍後再說
          </button>
        </div>
      </div>
    </div>
  );
}
