//! One track from YouTube to a finished, tagged file in the music folder.

use crate::history::History;
use crate::naming::{self, Names};
use crate::queue::{Failure, Reporter, State};
use crate::settings::{Format, Settings};
use crate::source::{explain, valid_id};
use crate::tools::Tools;
use crate::{audio, files, proc, tags};
use lofty::tag::Tag;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub struct Spec {
    pub id: String,
    /// Subfolder for a playlist, if it gets its own.
    pub subfolder: Option<String>,
    /// As they were when the download was requested.
    pub settings: Settings,
    /// Download even if the history already has it.
    pub again: bool,
}

pub fn run(tools: &Tools, history: &History, spec: &Spec, r: &Reporter<Spec>) -> Result<(State, PathBuf), Failure> {
    if !valid_id(&spec.id) {
        return Err(format!("\"{}\" is not a YouTube video ID.", spec.id).into());
    }
    if !spec.again {
        if let Some(e) = history.get(&spec.id) {
            return Ok((State::Skipped, e.path));
        }
    }
    let s = &spec.settings;
    r.progress(State::Downloading, 0.0);
    let work = tools.work_dir()?;
    let w = &work.0;

    let mut cmd = tools.ytdlp_cmd(&work);
    cmd.args(["--no-playlist", "--newline", "--progress-template", "download:PROG %(progress._percent_str)s"]);
    cmd.args(["--match-filters", "!is_live", "--write-info-json", "-o", "audio.%(ext)s", "-o", "infojson:meta"]);
    if s.embed_cover {
        cmd.args(["--write-thumbnail", "-o", "thumbnail:cover.%(ext)s"]);
    }
    cmd.args(["-f", if s.format == Format::M4a { "bestaudio[ext=m4a]/bestaudio/best" } else { "bestaudio/best" }]);
    cmd.args(["--", &format!("https://www.youtube.com/watch?v={}", spec.id)]);

    let mut names = None;
    let done = proc::run(&mut cmd, &r.stop, |line| {
        if let Some(p) = line.strip_prefix("PROG").and_then(|p| p.trim().trim_end_matches('%').parse().ok()) {
            // The details are on disk before the first byte of audio arrives.
            if names.is_none() {
                names = read_names(w);
                if let Some(n) = &names {
                    r.update(|v| (v.artist, v.title) = (n.artist.clone(), n.title.clone()));
                }
            }
            r.progress(State::Downloading, p);
        }
    })
    .map_err(|e| e.to_string())?;
    if !done.ok {
        return Err(explain(&done.stderr));
    }
    let Some(source) = find(w, "audio.") else {
        return Err("This is a live stream, so there is no finished track to save yet.".to_string().into());
    };
    let names = names
        .or_else(|| read_names(w))
        .ok_or_else(|| "yt-dlp delivered the audio without the track's details.".to_string())?;

    r.progress(State::Converting, 0.0);
    let info = audio::info(tools, &source, &r.stop)?.ok_or_else(|| "This video has no sound.".to_string())?;
    let ext = s.format.ext();
    let out = w.join(format!("out.{ext}"));
    audio::transcode(tools, &source, &out, &info, s.format, s.quality, &r.stop, |p| r.progress(State::Converting, p))?;

    let mut tag = Tag::new(tags::tag_type(s.format));
    if s.embed_tags {
        tags::set_names(&mut tag, &names);
        let rate = info.kbps.map(|k| format!(", {k} kbps {}", info.codec_name())).unwrap_or_default();
        tags::set_origin(&mut tag, &format!("YouTube{rate}"));
    }
    if s.embed_cover {
        // A video without a thumbnail is still worth having.
        if let Some(thumb) = find(w, "cover.") {
            let jpg = w.join("square.jpg");
            audio::square_cover(tools, &thumb, &jpg, &r.stop)?;
            tag.push_picture(tags::jpeg_cover(std::fs::read(&jpg).map_err(|e| format!("Could not read the cover: {e}"))?));
        }
    }
    tags::save(&tag, &out)?;
    if r.stop.is_stopped() {
        return Err(String::new().into());
    }

    let dir = match &spec.subfolder {
        Some(name) => s.folder.join(folder_name(name)),
        None => s.folder.clone(),
    };
    let path = files::place(&out, &dir, &naming::file_stem(&s.template, &names), ext)?;
    history.add(&spec.id, path.clone())?;
    Ok((State::Done, path))
}

/// The same 80-character cut as the old playlist-mp3 tool, so folders keep their names.
fn folder_name(playlist: &str) -> String {
    let short: String = naming::safe_name(playlist).chars().take(80).collect();
    naming::safe_name(&short)
}

fn find(dir: &Path, prefix: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| Some(e.ok()?.path()))
        .find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(prefix)) && p.extension().is_none_or(|e| e != "part"))
}

fn read_names(dir: &Path) -> Option<Names> {
    let v: Value = serde_json::from_slice(&std::fs::read(find(dir, "meta")?).ok()?).ok()?;
    let t = |k: &str| v[k].as_str().unwrap_or("");
    let channel = if t("channel").is_empty() { t("uploader") } else { t("channel") };
    Some(naming::resolve(t("title"), t("track"), t("artist"), t("album"), channel))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::{Queue, View};
    use crate::settings::Quality;
    use lofty::prelude::*;
    use std::sync::{mpsc::channel, Arc, Mutex};
    use std::time::Duration;

    #[test]
    fn folder_names() {
        assert_eq!(folder_name("Set 1/2: Топ"), "Set 1-2 - Топ");
        assert_eq!(folder_name(&"я".repeat(100)).chars().count(), 80);
    }

    struct Rig {
        dir: PathBuf,
        queue: Arc<Queue<Spec>>,
        views: std::sync::mpsc::Receiver<View>,
    }

    impl Rig {
        fn new(name: &str) -> Rig {
            let dir = files::test_dir(name);
            let tools = crate::tools::test_tools(&dir.join("data"));
            let history = History::open(dir.join("history.json")).unwrap();
            let (tx, views) = channel::<View>();
            let tx = Mutex::new(tx);
            let queue = Queue::start(2, Arc::new(move |v| { let _ = tx.lock().unwrap().send(v); }), move |s, r| run(&tools, &history, s, r));
            Rig { dir, queue, views }
        }

        fn get(&self, id: &str, format: Format, again: bool) -> View {
            let settings = Settings { format, quality: Quality::V0, folder: self.dir.join("Музика"), ..Default::default() };
            let view = View::new("downloads", id.into(), "".into(), "".into(), None);
            self.queue.add(vec![(Spec { id: id.into(), subfolder: Some("Сет: 1".into()), settings, again }, view)]);
            loop {
                let v = self.views.recv_timeout(Duration::from_secs(120)).unwrap();
                if !matches!(v.state, State::Waiting | State::Downloading | State::Converting) {
                    println!("{id} {format:?}: {:?} {:?} {} {}", v.state, v.path, v.error, v.detail);
                    return v;
                }
            }
        }

        /// A real song, checked down to its tags.
        fn check_song(&self, format: Format) {
            let v = self.get("lXc8EHmFXOM", format, true);
            assert_eq!(v.state, State::Done);
            let p = v.path.unwrap();
            assert_eq!(p.file_name().unwrap().to_string_lossy(), format!("Bicep - Glue.{}", format.ext()));
            assert_eq!(p.parent().unwrap().file_name().unwrap().to_string_lossy(), "Сет - 1");
            let file = lofty::read_from_path(&p).unwrap();
            let tag = file.tag(tags::tag_type(format)).unwrap();
            assert_eq!((tag.artist().unwrap().as_ref(), tag.title().unwrap().as_ref()), ("Bicep", "Glue"));
            assert_eq!(tag.picture_count(), 1);
            let origin = tags::origin(&p).unwrap_or_else(|| panic!("no origin in {format:?}"));
            assert!(origin.starts_with("YouTube, 1") && origin.contains(" kbps "), "{origin}");
            assert!((268..272).contains(&file.properties().duration().as_secs()));
        }

        fn finish(self) {
            assert_eq!(std::fs::read_dir(self.dir.join("data").join("temp")).unwrap().count(), 0, "scratch folders left behind");
            std::fs::remove_dir_all(&self.dir).unwrap();
        }
    }

    #[test]
    #[ignore = "network"]
    fn real_mp3_and_m4a() {
        let rig = Rig::new("lossy");
        rig.check_song(Format::Mp3);
        rig.check_song(Format::M4a);
        rig.finish();
    }

    #[test]
    #[ignore = "network"]
    fn real_flac_and_wav() {
        let rig = Rig::new("lossless");
        rig.check_song(Format::Flac);
        rig.check_song(Format::Wav);
        rig.finish();
    }

    #[test]
    #[ignore = "network"]
    fn real_duplicates_and_errors() {
        let rig = Rig::new("twice");
        rig.check_song(Format::Mp3);
        assert_eq!(rig.get("lXc8EHmFXOM", Format::Mp3, false).state, State::Skipped);
        assert!(rig.get("lXc8EHmFXOM", Format::Mp3, true).path.unwrap().ends_with("Bicep - Glue (2).mp3"));
        let gone = rig.get("aaaaaaaaaaa", Format::Mp3, false);
        assert_eq!(gone.state, State::Failed);
        assert!(gone.error.contains("isn't available") && gone.detail.contains("ERROR"));
        rig.finish();
    }
}
