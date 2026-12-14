use super::{CancellationToken, EngineError, EngineStatus, PdfEngineAdapter, VersionRequirement};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use tokio::process::Command;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum GhostscriptPreset {
    /// Conservative image downsampling (150 DPI, JPEG quality 85).
    Light,
    /// Balanced size and readability (120 DPI, JPEG quality 75).
    Standard,
    /// Aggressive compression with visible quality trade-off (72 DPI, JPEG quality 55).
    Strong,
    /// User-defined DPI (50..=300) and JPEG quality (30..=95).
    Custom { dpi: u32, jpeg_quality: u32 },
}

#[derive(Debug, Clone)]
pub struct GhostscriptCompressInput {
    pub input_path: PathBuf,
    pub output_path: PathBuf,
    pub preset: GhostscriptPreset,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GhostscriptOutput {
    pub stdout: String,
    pub stderr: String,
}

/// Optional Ghostscript adapter.
/// Ghostscript is AGPL-3.0 / Artifex Commercial and MUST NOT be bundled in
/// closed-source builds without explicit licensing confirmation.
pub struct GhostscriptAdapter;

impl GhostscriptAdapter {
    pub fn new() -> Self {
        Self
    }

    pub fn build_compress_args(input: &GhostscriptCompressInput) -> Vec<OsString> {
        let (pdf_settings, color_dpi, gray_dpi, mono_dpi, jpeg_q) = match input.preset {
            GhostscriptPreset::Light => ("/printer", 150, 150, 300, 85),
            GhostscriptPreset::Standard => ("/ebook", 120, 120, 200, 75),
            GhostscriptPreset::Strong => ("/screen", 72, 72, 150, 55),
            GhostscriptPreset::Custom { dpi, jpeg_quality } => {
                let clamped_dpi = dpi.clamp(50, 300);
                let clamped_q = jpeg_quality.clamp(30, 95);
                ("/ebook", clamped_dpi, clamped_dpi, (clamped_dpi * 2).min(300), clamped_q)
            }
        };

        let mut output_arg = OsString::from("-sOutputFile=");
        output_arg.push(input.output_path.as_os_str());

        vec![
            OsString::from("-sDEVICE=pdfwrite"),
            OsString::from("-dCompatibilityLevel=1.4"),
            OsString::from(format!("-dPDFSETTINGS={pdf_settings}")),
            OsString::from("-dNOPAUSE"),
            OsString::from("-dQUIET"),
            OsString::from("-dBATCH"),
            OsString::from("-dDetectDuplicateImages=true"),
            OsString::from("-dDownsampleColorImages=true"),
            OsString::from("-dColorImageDownsampleType=/Bicubic"),
            OsString::from(format!("-dColorImageResolution={color_dpi}")),
            OsString::from("-dDownsampleGrayImages=true"),
            OsString::from("-dGrayImageDownsampleType=/Bicubic"),
            OsString::from(format!("-dGrayImageResolution={gray_dpi}")),
            OsString::from("-dDownsampleMonoImages=true"),
            OsString::from(format!("-dMonoImageResolution={mono_dpi}")),
            OsString::from(format!("-dJPEGQ={jpeg_q}")),
            output_arg,
            input.input_path.clone().into_os_string(),
        ]
    }
}

impl Default for GhostscriptAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl PdfEngineAdapter for GhostscriptAdapter {
    type Input = GhostscriptCompressInput;
    type Output = GhostscriptOutput;

    fn id(&self) -> &'static str {
        "ghostscript"
    }

    fn name(&self) -> &'static str {
        "Ghostscript"
    }

    fn min_version(&self) -> VersionRequirement {
        VersionRequirement::new(10, 0, 0)
    }

    fn locate_executable(&self) -> Option<PathBuf> {
        if let Ok(path_var) = std::env::var("PATH") {
            for dir in std::env::split_paths(&path_var) {
                let candidate = dir.join("gswin64c.exe");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        None
    }

    async fn inspect(&self) -> EngineStatus {
        let Some(exe) = self.locate_executable() else {
            return EngineStatus {
                id: self.id().to_string(),
                name: self.name().to_string(),
                available: false,
                version: None,
                executable_path: None,
                license: "AGPL-3.0 / Commercial".to_string(),
                bundled: false,
                note: Some("未偵測到系統 Ghostscript；依授權政策不納入預設發行包。".to_string()),
            };
        };

        let mut cmd = Command::new(&exe);
        cmd.arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        match cmd.output().await {
            Ok(out) if out.status.success() => {
                let ver = String::from_utf8_lossy(&out.stdout).trim().to_string();
                EngineStatus {
                    id: self.id().to_string(),
                    name: self.name().to_string(),
                    available: true,
                    version: Some(ver),
                    executable_path: Some(exe.display().to_string()),
                    license: "AGPL-3.0 / Commercial".to_string(),
                    bundled: false,
                    note: Some("偵測到使用者本機安裝之 Ghostscript，可啟用圖片重新取樣壓縮。".to_string()),
                }
            }
            _ => EngineStatus {
                id: self.id().to_string(),
                name: self.name().to_string(),
                available: false,
                version: None,
                executable_path: Some(exe.display().to_string()),
                license: "AGPL-3.0 / Commercial".to_string(),
                bundled: false,
                note: Some("無法執行系統 Ghostscript。".to_string()),
            },
        }
    }

    async fn execute(
        &self,
        input: Self::Input,
        mut cancel: CancellationToken,
    ) -> Result<Self::Output, EngineError> {
        if cancel.is_cancelled() {
            return Err(EngineError::Cancelled {
                engine: self.id().to_string(),
            });
        }

        let exe = self.locate_executable().ok_or_else(|| EngineError::NotFound {
            engine: self.id().to_string(),
        })?;

        let args = Self::build_compress_args(&input);
        let mut cmd = Command::new(&exe);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        #[cfg(windows)]
        {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(|e| EngineError::SpawnFailed {
            engine: self.id().to_string(),
            reason: e.to_string(),
        })?;

        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();

        let wait_and_drain = async {
            tokio::join!(
                child.wait(),
                read_pipe(stdout_pipe),
                read_pipe(stderr_pipe),
            )
        };

        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = child.kill().await;
                Err(EngineError::Cancelled {
                    engine: self.id().to_string(),
                })
            }
            (res, stdout, stderr) = wait_and_drain => {
                let status = res.map_err(|e| EngineError::SpawnFailed {
                    engine: self.id().to_string(),
                    reason: e.to_string(),
                })?;

                if status.success() {
                    Ok(GhostscriptOutput { stdout, stderr })
                } else {
                    Err(EngineError::ExecutionFailed {
                        engine: self.id().to_string(),
                        code: status.code(),
                        stderr: if stderr.is_empty() { stdout } else { stderr },
                    })
                }
            }
        }
    }
}

async fn read_pipe<R: tokio::io::AsyncRead + Unpin>(pipe: Option<R>) -> String {
    use tokio::io::AsyncReadExt;
    let Some(mut reader) = pipe else {
        return String::new();
    };
    let mut buf = Vec::new();
    if reader.read_to_end(&mut buf).await.is_ok() {
        String::from_utf8_lossy(&buf).trim().to_string()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_produce_distinct_verifiable_arguments() {
        let make = |preset| {
            GhostscriptAdapter::build_compress_args(&GhostscriptCompressInput {
                input_path: PathBuf::from("in.pdf"),
                output_path: PathBuf::from("out.pdf"),
                preset,
            })
        };

        let light = make(GhostscriptPreset::Light);
        let standard = make(GhostscriptPreset::Standard);
        let strong = make(GhostscriptPreset::Strong);
        let custom = make(GhostscriptPreset::Custom {
            dpi: 96,
            jpeg_quality: 65,
        });

        assert_ne!(light, standard);
        assert_ne!(standard, strong);
        assert!(light.contains(&OsString::from("-dColorImageResolution=150")));
        assert!(standard.contains(&OsString::from("-dColorImageResolution=120")));
        assert!(strong.contains(&OsString::from("-dColorImageResolution=72")));
        assert!(custom.contains(&OsString::from("-dColorImageResolution=96")));
        assert!(custom.contains(&OsString::from("-dJPEGQ=65")));
    }
}
