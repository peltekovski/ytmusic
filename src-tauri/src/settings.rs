use crate::naming;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Mp3,
    M4a,
    Flac,
    Wav,
}

impl Format {
    pub fn ext(self) -> &'static str {
        match self {
            Format::Mp3 => "mp3",
            Format::M4a => "m4a",
            Format::Flac => "flac",
            Format::Wav => "wav",
        }
    }
}

/// By FFmpeg's codec name.
pub fn lossless(codec: &str) -> bool {
    codec.starts_with("pcm_") || ["flac", "alac", "ape", "wavpack", "tta"].contains(&codec)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Quality {
    V0,
    #[serde(rename = "320")]
    K320,
    #[serde(rename = "256")]
    K256,
    #[serde(rename = "192")]
    K192,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub format: Format,
    pub quality: Quality,
    pub folder: PathBuf,
    pub playlist_folders: bool,
    pub template: String,
    pub embed_cover: bool,
    pub embed_tags: bool,
    pub convert_format: Format,
    pub convert_quality: Quality,
    pub convert_folder: PathBuf,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            format: Format::Mp3,
            quality: Quality::V0,
            folder: PathBuf::new(),
            playlist_folders: true,
            template: naming::DEFAULT_TEMPLATE.into(),
            embed_cover: true,
            embed_tags: true,
            convert_format: Format::Mp3,
            convert_quality: Quality::K320,
            convert_folder: PathBuf::new(),
        }
    }
}

impl Settings {
    /// Reads the saved settings. A file that can't be read is kept aside, not
    /// overwritten, and the reason is returned so that the app can show it.
    pub fn load(path: &Path, music: &Path) -> (Settings, Option<String>) {
        let mut problem = None;
        let mut s = match std::fs::read(path) {
            Ok(data) => serde_json::from_slice(&data).unwrap_or_else(|e| {
                let aside = path.with_extension("unreadable.json");
                let _ = std::fs::rename(path, &aside);
                problem = Some(format!("The saved settings could not be read ({e}), so defaults are used. The old file is {}.", aside.display()));
                Settings::default()
            }),
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    problem = Some(format!("Could not open {}: {e}", path.display()));
                }
                Settings::default()
            }
        };
        if s.folder.as_os_str().is_empty() {
            s.folder = music.join("YTMusic");
        }
        if s.convert_folder.as_os_str().is_empty() {
            s.convert_folder = music.join("YTMusic").join("Converted");
        }
        (s, problem)
    }

    pub fn check(&self) -> Result<(), String> {
        naming::check_template(&self.template)?;
        for f in [&self.folder, &self.convert_folder] {
            if !f.is_absolute() {
                return Err(format!("Choose a full folder path; got \"{}\".", f.display()));
            }
        }
        Ok(())
    }
}
