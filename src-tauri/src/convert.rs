//! Converts files already on disk. The originals are only ever read.

use crate::naming::{self, Names};
use crate::queue::{Failure, Reporter, State};
use crate::settings::{Format, Quality};
use crate::source::Track;
use crate::tools::Tools;
use crate::{audio, files, tags};
use lofty::prelude::*;
use lofty::tag::Tag;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

/// What to pick up inside a dropped folder. A file dropped by itself is always
/// tried, whatever its name says.
const MEDIA: &[&str] = &[
    "mp3", "m4a", "aac", "flac", "wav", "aif", "aiff", "aifc", "ogg", "oga", "opus", "wma", "alac", "ape", "wv", "mka",
    "ac3", "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "flv", "mpg", "mpeg", "ts", "3gp",
];

pub struct Spec {
    pub input: PathBuf,
    pub folder: PathBuf,
    pub format: Format,
    pub quality: Quality,
}

/// Files and folders as the interface lists them; the path is the ID.
pub fn scan(paths: Vec<PathBuf>) -> Vec<Track> {
    let mut found = Vec::new();
    for p in paths {
        if p.is_dir() {
            let known = |p: &Path| p.extension().is_some_and(|e| MEDIA.contains(&e.to_string_lossy().to_lowercase().as_str()));
            found.extend(
                WalkDir::new(p).sort_by_file_name().into_iter().flatten().filter(|e| e.file_type().is_file() && known(e.path())).map(|e| e.into_path()),
            );
        } else if p.is_file() {
            found.push(p);
        }
    }
    let name = |p: Option<&Path>| p.and_then(|p| p.file_name()).unwrap_or_default().to_string_lossy().into_owned();
    found
        .iter()
        .map(|p| Track {
            id: p.to_string_lossy().into_owned(),
            title: name(Some(p)),
            artist: name(p.parent()),
            album: String::new(),
            seconds: None,
            cover: String::new(),
        })
        .collect()
}

pub fn run(tools: &Tools, spec: &Spec, r: &Reporter<Spec>) -> Result<(State, PathBuf), Failure> {
    r.progress(State::Converting, 0.0);
    if !spec.input.is_file() {
        return Err(format!("{} isn't there anymore.", spec.input.display()).into());
    }
    let info = audio::info(tools, &spec.input, &r.stop)?.ok_or_else(|| "There is no sound in this file.".to_string())?;
    let work = tools.work_dir()?;
    let ext = spec.format.ext();
    let out = work.0.join(format!("out.{ext}"));
    audio::transcode(tools, &spec.input, &out, &info, spec.format, spec.quality, &r.stop, |p| r.progress(State::Converting, p))?;

    let stem = spec.input.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let names = names_for(&info, &stem);
    let mut tag = carried_tag(&spec.input, spec.format);
    tags::set_names(&mut tag, &names);
    if let Err(e) = tags::save(&tag, &out) {
        // Some odd field of the source can't be stored in the new format. Keep what matters.
        let mut plain = Tag::new(tags::tag_type(spec.format));
        tags::set_names(&mut plain, &names);
        tag.pictures().iter().take(1).for_each(|p| plain.push_picture(p.clone()));
        tags::save(&plain, &out).map_err(|e2| format!("{e} {e2}"))?;
    }
    if r.stop.is_stopped() {
        return Err(String::new().into());
    }
    Ok((State::Done, files::place(&out, &spec.folder, &naming::safe_name(&stem), ext)?))
}

/// The file's own artist and title, or, when it has no title, the ones in its name.
fn names_for(info: &audio::Info, stem: &str) -> Names {
    let mut n = Names { artist: info.artist.clone(), title: info.title.clone(), album: info.album.clone() };
    if n.title.is_empty() {
        let (artist, title) = naming::split_artist(stem).unwrap_or((String::new(), stem.to_string()));
        n.title = title;
        if n.artist.is_empty() {
            n.artist = artist;
        }
    }
    n
}

/// Everything the source's tags hold (cover, key, BPM, comments), in the new format's form.
fn carried_tag(input: &Path, format: Format) -> Tag {
    let kind = tags::tag_type(format);
    let read = lofty::probe::Probe::open(input).and_then(|p| p.guess_file_type()?.read());
    let mut tag = Tag::new(kind);
    // Containers lofty doesn't know, such as MKV, still get their names from FFmpeg.
    let Ok(file) = read else { return tag };
    let first = file.primary_tag().or_else(|| file.first_tag());
    if let Some(t) = first {
        tag = t.clone();
        for other in file.tags().iter().filter(|o| o.tag_type() != t.tag_type()) {
            for item in other.items().filter(|i| t.get(i.key()).is_none()) {
                tag.insert_unchecked(item.clone());
            }
            if tag.picture_count() == 0 {
                other.pictures().iter().for_each(|p| tag.push_picture(p.clone()));
            }
        }
    }
    tag.re_map(kind);
    tag.remove_key(ItemKey::EncoderSoftware);
    tag.remove_key(ItemKey::EncoderSettings);
    tag
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proc::{self, Stop};
    use crate::queue::{Queue, View};
    use std::sync::{mpsc::channel, Arc, Mutex};
    use std::time::Duration;

    /// Makes a two-second source with FFmpeg, tagged and with a cover unless it is a video.
    fn make(tools: &Tools, dir: &Path, name: &str, args: &[&str]) -> PathBuf {
        let p = dir.join(name);
        let mut c = tools.ffmpeg_cmd();
        c.args(["-f", "lavfi", "-i", "sine=frequency=440:duration=2:sample_rate=44100"]).args(args).arg(&p);
        let r = proc::run(&mut c, &Stop::default(), |_| {}).unwrap();
        assert!(r.ok, "{name}: {}", r.stderr);
        p
    }

    #[test]
    fn converts_everything_and_keeps_tags() {
        let d = files::test_dir("convert");
        let tools = Arc::new(crate::tools::test_tools(&d.join("data")));
        let src = d.join("Извор");
        std::fs::create_dir_all(src.join("под")).unwrap();
        let cover = d.join("cover.jpg");
        let mut c = tools.ffmpeg_cmd();
        c.args(["-f", "lavfi", "-i", "color=red:s=64x64", "-frames:v", "1"]).arg(&cover);
        assert!(proc::run(&mut c, &Stop::default(), |_| {}).unwrap().ok);
        let tagged = |p: &Path, kind| {
            let mut t = Tag::new(kind);
            tags::set_names(&mut t, &Names { artist: "Тоше".into(), title: "Студена".into(), album: "Албум".into() });
            t.insert_text(ItemKey::InitialKey, "8A".into());
            t.insert_text(ItemKey::Comment, "note".into());
            t.push_picture(tags::jpeg_cover(std::fs::read(&cover).unwrap()));
            tags::save(&t, p).unwrap();
        };
        use lofty::tag::TagType::*;
        tagged(&make(&tools, &src, "a.mp3", &["-c:a", "libmp3lame"]), Id3v2);
        tagged(&make(&tools, &src, "b.flac", &["-c:a", "flac", "-sample_fmt", "s32", "-ar", "96000"]), VorbisComments);
        tagged(&make(&tools, &src, "c.m4a", &["-c:a", "aac"]), Mp4Ilst);
        tagged(&make(&tools, &src, "d.wav", &["-c:a", "pcm_s16le"]), Id3v2);
        tagged(&make(&tools, &src, "e.aiff", &["-c:a", "pcm_s16be"]), Id3v2);
        let video = ["-f", "lavfi", "-i", "color=blue:s=64x64:d=2", "-c:v", "mpeg4", "-c:a", "aac", "-metadata"];
        make(&tools, &src.join("под"), "f.mp4", &[&video[..], &["title=Студена", "-metadata", "artist=Тоше"]].concat());
        make(&tools, &src.join("под"), "g.mkv", &[&video[..], &["title=Студена", "-metadata", "artist=Тоше"]].concat());
        make(&tools, &src.join("под"), "Тоше - Студена.wav", &[]);
        make(&tools, &src.join("под"), "mute.mp4", &["-f", "lavfi", "-i", "color=blue:s=64x64:d=1", "-map", "1:v", "-c:v", "mpeg4"]);
        std::fs::write(src.join("notes.txt"), "x").unwrap();
        std::fs::write(src.join("broken.mp3"), "not audio at all").unwrap();

        let found = scan(vec![src.clone()]);
        assert_eq!(found.len(), 10, "{found:?}");
        assert!(found.iter().all(|t| !t.title.ends_with(".txt")));

        let (tx, rx) = channel::<View>();
        let tx = Mutex::new(tx);
        let t2 = tools.clone();
        let q = Queue::start(4, Arc::new(move |v| { let _ = tx.lock().unwrap().send(v); }), move |s: &Spec, r| run(&t2, s, r));
        for format in [Format::Mp3, Format::M4a, Format::Flac, Format::Wav] {
            let out = d.join("Излез").join(format.ext());
            q.add(found.iter().map(|t| {
                let view = View::new("converts", t.id.clone(), "".into(), t.title.clone(), None);
                (Spec { input: t.id.clone().into(), folder: out.clone(), format, quality: Quality::K320 }, view)
            }).collect());
            let mut left = found.len();
            while left > 0 {
                let v = rx.recv_timeout(Duration::from_secs(30)).unwrap();
                if matches!(v.state, State::Waiting | State::Converting) { continue; }
                left -= 1;
                match v.title.as_str() {
                    "broken.mp3" => assert!(v.error.contains("can't be read"), "{v:?}"),
                    "mute.mp4" => assert!(v.error.contains("no sound"), "{v:?}"),
                    _ => {
                        assert_eq!(v.state, State::Done, "{v:?}");
                        let file = lofty::read_from_path(v.path.as_ref().unwrap()).unwrap();
                        let tag = file.tag(tags::tag_type(format)).unwrap();
                        assert_eq!((tag.artist().unwrap().as_ref(), tag.title().unwrap().as_ref()), ("Тоше", "Студена"), "{v:?}");
                        assert!((1900..2200).contains(&file.properties().duration().as_millis()), "{v:?}");
                        if v.title.len() < 7 && !["f.mp4", "g.mkv"].contains(&v.title.as_str()) {
                            assert_eq!(tag.picture_count(), 1, "{v:?}");
                            assert_eq!(tag.album().unwrap(), "Албум", "{v:?}");
                            assert_eq!(tag.get_string(ItemKey::InitialKey), Some("8A"), "{v:?} {format:?}");
                            assert_eq!(tag.comment().unwrap(), "note", "{v:?} {format:?}");
                        }
                        let depth = file.properties().bit_depth();
                        match (v.title.as_str(), format) {
                            ("b.flac", Format::Flac | Format::Wav) => assert_eq!(depth, Some(24)),
                            (_, Format::Flac | Format::Wav) => assert_eq!(depth, Some(16), "{v:?}"),
                            _ => {}
                        }
                    }
                }
            }
        }
        assert!(src.join("a.mp3").exists() && !src.join("a.wav").exists());
        std::fs::remove_dir_all(d).unwrap();
    }
}
