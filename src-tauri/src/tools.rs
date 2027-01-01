//! Finds and runs the bundled tools, and keeps yt-dlp up to date.
//!
//! FFmpeg and Deno are used from the install folder. yt-dlp breaks whenever
//! YouTube changes, so the app runs its own copy in its data folder, where
//! "Check for update" can replace it. The installed copy is the spare: it is
//! used on first start, when it is newer, and when the working copy is damaged.

use crate::files::write_atomic;
use crate::proc::{self, Stop};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

const RELEASE_API: &str = "https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest";
const RELEASE_FILES: &str = "https://github.com/yt-dlp/yt-dlp/releases/download";
/// A connection or small reply slower than this is reported instead of hanging
/// the button. Replies measured here on 2026-12-31 took under 2 s.
const REPLY_TIMEOUT: Duration = Duration::from_secs(30);

/// What yt-dlp calls its program for this system on its releases page.
const YTDLP_ASSET: &str = if cfg!(windows) {
    "yt-dlp.exe"
} else if cfg!(target_os = "macos") {
    "yt-dlp_macos"
} else {
    "yt-dlp_linux"
};

/// A program's file name on this system.
fn exe(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

#[derive(Serialize, Deserialize, Clone)]
struct Installed {
    version: String,
    sha256: String,
}

pub struct Tools {
    bundled: PathBuf,
    data: PathBuf,
}

/// A scratch folder, removed when the work is over.
pub struct WorkDir(pub PathBuf);

impl Drop for WorkDir {
    fn drop(&mut self) {
        // A just-killed tool can hold a file for a moment; `Tools::open` clears leftovers.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sha256(path: &Path) -> std::io::Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path)?, &mut hash)?;
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// yt-dlp versions are dates, such as 2026.12.12, sometimes with a fourth part.
pub fn newer(a: &str, b: &str) -> bool {
    let parts = |s: &str| s.split('.').map(|p| p.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    parts(a) > parts(b)
}

/// Windows reads TEMP or TMP, macOS reads TMPDIR.
fn temp_in<'a>(c: &'a mut Command, work: &WorkDir) -> &'a mut Command {
    c.env("TEMP", &work.0).env("TMP", &work.0).env("TMPDIR", &work.0)
}

impl Tools {
    pub fn open(bundled: PathBuf, data: PathBuf) -> Result<Tools, String> {
        for f in [exe("yt-dlp"), "yt-dlp.version".into(), exe("ffmpeg"), exe("ffprobe"), exe("deno")] {
            if !bundled.join(&f).is_file() {
                return Err(format!("{} is missing. Install YTMusic again to restore it.", bundled.join(&f).display()));
            }
        }
        // Tauri can hand out \\?\ paths, which FFmpeg and yt-dlp don't always accept.
        let plain = |p: PathBuf| p.to_str().and_then(|s| s.strip_prefix(r"\\?\")).map(PathBuf::from).unwrap_or(p);
        let t = Tools { bundled: plain(bundled), data: plain(data) };
        let _ = std::fs::remove_dir_all(t.data.join("temp"));
        t.ensure_ytdlp()?;
        Ok(t)
    }

    fn ytdlp(&self) -> PathBuf {
        self.data.join("tools").join(exe("yt-dlp"))
    }

    fn record(&self) -> PathBuf {
        self.data.join("tools").join("yt-dlp.json")
    }

    fn installed(&self) -> Option<Installed> {
        serde_json::from_slice(&std::fs::read(self.record()).ok()?).ok()
    }

    pub fn ytdlp_version(&self) -> String {
        self.installed().map(|i| i.version).unwrap_or_else(|| "unknown".into())
    }

    fn ensure_ytdlp(&self) -> Result<(), String> {
        let spare_version = std::fs::read_to_string(self.bundled.join("yt-dlp.version")).unwrap_or_default().trim().to_string();
        if let Some(i) = self.installed() {
            let intact = sha256(&self.ytdlp()).is_ok_and(|h| h == i.sha256);
            if intact && !newer(&spare_version, &i.version) {
                return Ok(());
            }
        }
        self.swap_in(&self.bundled.join(exe("yt-dlp")), &spare_version)
    }

    /// Makes a copy of `from` the working yt-dlp.
    fn swap_in(&self, from: &Path, version: &str) -> Result<(), String> {
        let dir = self.data.join("tools");
        let fail = |e: std::io::Error| format!("Could not set up yt-dlp in {}: {e}", dir.display());
        std::fs::create_dir_all(&dir).map_err(fail)?;
        let new = dir.join(exe("yt-dlp.new"));
        if from != new {
            std::fs::copy(from, &new).map_err(fail)?;
        }
        let hash = sha256(&new).map_err(fail)?;
        std::fs::rename(&new, self.ytdlp()).map_err(fail)?;
        let record = Installed { version: version.into(), sha256: hash };
        write_atomic(&self.record(), &serde_json::to_vec(&record).unwrap()).map_err(fail)
    }

    pub fn work_dir(&self) -> Result<WorkDir, String> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let d = self.data.join("temp").join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
        std::fs::create_dir_all(&d).map_err(|e| format!("Could not create {}: {e}", d.display()))?;
        Ok(WorkDir(d))
    }

    /// yt-dlp unpacks itself into the temp folder on every start. Pointing that
    /// at `work` means a stopped download leaves nothing behind in the system's own.
    pub fn ytdlp_cmd(&self, work: &WorkDir) -> Command {
        let mut c = Command::new(self.ytdlp());
        c.current_dir(&work.0);
        temp_in(&mut c, work);
        c.args(["--ignore-config", "--encoding", "utf-8", "--no-js-runtimes", "--js-runtimes"]);
        c.arg(format!("deno:{}", self.bundled.join(exe("deno")).display()));
        c.arg("--ffmpeg-location").arg(&self.bundled);
        c.arg("--cache-dir").arg(self.data.join("cache"));
        c
    }

    pub fn ffmpeg_cmd(&self) -> Command {
        let mut c = Command::new(self.bundled.join(exe("ffmpeg")));
        c.args(["-hide_banner", "-nostdin", "-loglevel", "error", "-y"]);
        c
    }

    pub fn ffprobe_cmd(&self) -> Command {
        let mut c = Command::new(self.bundled.join(exe("ffprobe")));
        c.args(["-loglevel", "error"]);
        c
    }

    /// Installs the newest yt-dlp. Returns its version, or None if already current.
    pub fn update_ytdlp(&self) -> Result<Option<String>, String> {
        #[derive(Deserialize)]
        struct Release {
            tag_name: String,
        }
        let net = |e: ureq::Error| format!("Could not check for an update: {e}");
        let agent = agent();
        let latest: Release = agent.get(RELEASE_API).call().map_err(net)?.body_mut().read_json().map_err(net)?;
        let version = latest.tag_name;
        if !newer(&version, &self.ytdlp_version()) {
            return Ok(None);
        }
        let sums = agent
            .get(format!("{RELEASE_FILES}/{version}/SHA2-256SUMS"))
            .call()
            .map_err(net)?
            .body_mut()
            .read_to_string()
            .map_err(net)?;
        let expected = sums
            .lines()
            .filter_map(|l| l.split_once(char::is_whitespace))
            .find(|(_, name)| name.trim() == YTDLP_ASSET)
            .map(|(hash, _)| hash.to_lowercase())
            .ok_or_else(|| format!("yt-dlp {version} lists no checksum for {YTDLP_ASSET}, so it was not installed."))?;

        let new = self.data.join("tools").join(exe("yt-dlp.new"));
        let failed = |e: std::io::Error| format!("Could not download yt-dlp {version}: {e}");
        // No overall time limit: 23 MB can take minutes on a slow line.
        let mut body = agent
            .get(format!("{RELEASE_FILES}/{version}/{YTDLP_ASSET}"))
            .config()
            .timeout_global(None)
            .build()
            .call()
            .map_err(net)?;
        std::io::copy(&mut body.body_mut().as_reader(), &mut std::fs::File::create(&new).map_err(failed)?).map_err(failed)?;
        self.accept(&new, &version, &expected)?;
        Ok(Some(version))
    }

    /// Checks a downloaded yt-dlp and only then replaces the working one.
    fn accept(&self, new: &Path, version: &str, expected: &str) -> Result<(), String> {
        let check = || -> Result<(), String> {
            let got = sha256(new).map_err(|e| e.to_string())?;
            if got != expected {
                return Err(format!("yt-dlp {version} did not match its checksum (expected {expected}, got {got}). The current version stays in use."));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(new, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
            }
            let work = self.work_dir()?;
            let mut out = String::new();
            let r = proc::run(
                temp_in(Command::new(new).args(["--ignore-config", "--version"]), &work),
                &Stop::default(),
                |l| out.push_str(l),
            );
            match r {
                Ok(f) if f.ok => Ok(()),
                Ok(f) => Err(format!("yt-dlp {version} does not start, so the current version stays in use. {}", f.stderr.trim())),
                Err(e) => Err(format!("yt-dlp {version} does not start, so the current version stays in use. {e}")),
            }
        };
        if let Err(e) = check() {
            let _ = std::fs::remove_file(new);
            return Err(e);
        }
        self.swap_in(new, version)
    }
}

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(REPLY_TIMEOUT))
        .timeout_connect(Some(REPLY_TIMEOUT))
        .user_agent("YTMusic-desktop")
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                // The system's own certificate store; ureq's built-in list lacks some of Google's.
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

#[cfg(test)]
pub fn test_tools(data: &Path) -> Tools {
    Tools::open(Path::new(env!("CARGO_MANIFEST_DIR")).join("tools"), data.to_path_buf()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_dates() {
        assert!(newer("2026.12.12", "2026.9.30"));
        assert!(newer("2026.12.12.1", "2026.12.12"));
        assert!(!newer("2026.12.12", "2026.12.12"));
    }

    #[test]
    fn damaged_or_older_copy_is_replaced_and_newer_kept() {
        let d = crate::files::test_dir("tools");
        let t = test_tools(&d);
        let good = sha256(&t.ytdlp()).unwrap();

        std::fs::write(t.ytdlp(), "damaged").unwrap();
        assert_eq!(sha256(&test_tools(&d).ytdlp()).unwrap(), good);

        let set = |version: &str| {
            std::fs::write(t.ytdlp(), "other build").unwrap();
            let r = Installed { version: version.into(), sha256: sha256(&t.ytdlp()).unwrap() };
            std::fs::write(t.record(), serde_json::to_vec(&r).unwrap()).unwrap();
        };
        set("2020.01.01");
        assert_eq!(sha256(&test_tools(&d).ytdlp()).unwrap(), good);
        set("2999.01.01");
        assert_ne!(sha256(&test_tools(&d).ytdlp()).unwrap(), good);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn bad_updates_are_refused() {
        let d = crate::files::test_dir("update");
        let t = test_tools(&d);
        let before = sha256(&t.ytdlp()).unwrap();
        let new = d.join("tools").join(exe("yt-dlp.new"));
        std::fs::write(&new, "not a program").unwrap();
        let hash = sha256(&new).unwrap();
        assert!(t.accept(&new, "2999.01.01", "00").unwrap_err().contains("checksum"));
        std::fs::write(&new, "not a program").unwrap();
        assert!(t.accept(&new, "2999.01.01", &hash).unwrap_err().contains("does not start"));
        assert!(!new.exists());
        assert_eq!(sha256(&t.ytdlp()).unwrap(), before);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    #[ignore = "network"]
    fn updates_from_an_old_version() {
        let d = crate::files::test_dir("update-net");
        let t = test_tools(&d);
        assert_eq!(t.update_ytdlp().unwrap(), None);
        let mut r = t.installed().unwrap();
        r.version = "2020.01.01".into();
        std::fs::write(t.record(), serde_json::to_vec(&r).unwrap()).unwrap();
        let v = t.update_ytdlp().unwrap().unwrap();
        assert_eq!(t.ytdlp_version(), v);
        std::fs::remove_dir_all(d).unwrap();
    }
}
