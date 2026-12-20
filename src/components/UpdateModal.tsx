import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useAppStore } from "../store/useAppStore";

const GITHUB_LATEST_RELEASE_API =
  "https://api.github.com/repos/awei0604/PDF_Toolbox/releases/latest";

const FALLBACK_APP_VERSION = "1.0.0";

interface GithubReleaseAsset {
  name?: string;
  browser_download_url?: string;
}

interface GithubReleaseResponse {
  tag_name?: string;
  body?: string;
  zipball_url?: string;
  html_url?: string;
  assets?: GithubReleaseAsset[];
}

interface UpdateInfo {
  latestVersion: string;
  currentVersion: string;
  body: string;
  downloadUrl: string;
  releaseUrl: string;
}

function parseSemver(raw: string): [number, number, number] | null {
  const cleaned = raw.trim().replace(/^[vV]/, "").split("-")[0];
  const parts = cleaned.split(".");
  if (parts.length === 0) return null;
  const major = Number.parseInt(parts[0] ?? "0", 10);
  const minor = Number.parseInt(parts[1] ?? "0", 10);
  const patch = Number.parseInt(parts[2] ?? "0", 10);
  if (Number.isNaN(major) || Number.isNaN(minor) || Number.isNaN(patch)) {
    return null;
  }
  return [major, minor, patch];
}

function isNewerVersion(remoteRaw: string, localRaw: string): boolean {
  const r = parseSemver(remoteRaw);
  const l = parseSemver(localRaw);
  if (!r || !l) return false;
  if (r[0] !== l[0]) return r[0] > l[0];
  if (r[1] !== l[1]) return r[1] > l[1];
  return r[2] > l[2];
}

export default function UpdateModal() {
  const appVersion = useAppStore((s) => s.health?.appVersion ?? FALLBACK_APP_VERSION);
  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);
  const [openError, setOpenError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;

    async function checkLatestRelease() {
      try {
        const res = await fetch(GITHUB_LATEST_RELEASE_API, {
          headers: { Accept: "application/vnd.github+json" },
        });
        if (!res.ok) return;
        const data = (await res.json()) as GithubReleaseResponse;
        if (cancelled || !data.tag_name) return;

        if (!isNewerVersion(data.tag_name, appVersion)) return;

        const exeAsset = data.assets?.find(
          (a) =>
            a.browser_download_url &&
            a.name &&
            a.name.toLowerCase().endsWith(".exe"),
        );
        const downloadUrl =
          exeAsset?.browser_download_url ||
          data.zipball_url ||
          data.html_url ||
          "https://github.com/awei0604/PDF_Toolbox/releases/latest";
        const releaseUrl =
          data.html_url || "https://github.com/awei0604/PDF_Toolbox/releases/latest";

        setUpdateInfo({
          latestVersion: data.tag_name,
          currentVersion: appVersion,
          body: (data.body ?? "").trim(),
          downloadUrl,
          releaseUrl,
        });
      } catch {
        // Silently ignore offline or network errors so startup is never disrupted.
      }
    }

    void checkLatestRelease();
    return () => {
      cancelled = true;
    };
  }, [appVersion]);

  if (!updateInfo) return null;

  async function handleOpenUrl(url: string) {
    setOpenError(null);
    try {
      await invoke("open_external_url", { url });
    } catch (err) {
      setOpenError(String(err));
    }
  }

  return (
    <div
      className="modal-backdrop"
      role="presentation"
      onClick={() => setUpdateInfo(null)}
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
          最新版本：<strong>{updateInfo.latestVersion}</strong>（目前版本：v
          {updateInfo.currentVersion}）
        </p>
        {updateInfo.body && (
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
            {updateInfo.body}
          </pre>
        )}
        {openError && (
          <p className="modal-body" style={{ color: "#b91c1c" }}>
            {openError}
          </p>
        )}
        <div className="modal-actions">
          <button
            type="button"
            className="btn btn-primary"
            onClick={() => void handleOpenUrl(updateInfo.downloadUrl)}
          >
            立即下載更新
          </button>
          <button
            type="button"
            className="btn"
            onClick={() => void handleOpenUrl(updateInfo.releaseUrl)}
          >
            查看更新頁面
          </button>
          <button
            type="button"
            className="btn"
            onClick={() => setUpdateInfo(null)}
          >
            稍後再說
          </button>
        </div>
      </div>
    </div>
  );
}
