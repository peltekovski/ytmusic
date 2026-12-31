//! Reads YouTube links through yt-dlp, and explains its errors.

use crate::naming;
use crate::proc::{self, Stop};
use crate::queue::Failure;
use crate::tools::Tools;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub artist: String,
    pub title: String,
    #[serde(default)]
    pub album: String,
    pub seconds: Option<f64>,
    /// Empty means the standard thumbnail for this video ID.
    #[serde(default)]
    pub cover: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub title: String,
    pub is_playlist: bool,
    /// Private and deleted videos left out of `tracks`.
    pub hidden: usize,
    pub tracks: Vec<Track>,
}

pub fn valid_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Accepts YouTube links only: yt-dlp itself would open any address it is given.
pub fn check_link(link: &str) -> Result<String, Failure> {
    let link = link.trim();
    let full = if link.contains("://") { link.to_string() } else { format!("https://{link}") };
    let host = full
        .strip_prefix("https://")
        .or_else(|| full.strip_prefix("http://"))
        .map(|r| r.split(['/', '?', '#']).next().unwrap_or("").to_lowercase())
        .unwrap_or_default();
    if host == "youtu.be" || host == "youtube.com" || host.ends_with(".youtube.com") {
        Ok(full)
    } else {
        Err("That isn't a YouTube or YouTube Music link.".to_string().into())
    }
}

pub fn read_link(tools: &Tools, link: &str, stop: &Stop) -> Result<Listing, Failure> {
    let link = check_link(link)?;
    let work = tools.work_dir()?;
    let mut out = String::new();
    let r = proc::run(tools.ytdlp_cmd(&work).args(["--flat-playlist", "-J", "--", &link]), stop, |l| out.push_str(l))
        .map_err(|e| e.to_string())?;
    if stop.is_stopped() {
        return Err("Cancelled.".to_string().into());
    }
    if !r.ok {
        return Err(explain(&r.stderr));
    }
    let v: Value = serde_json::from_str(&out).map_err(|e| format!("yt-dlp gave an answer that can't be read: {e}"))?;
    parse_listing(&v)
}

fn parse_listing(v: &Value) -> Result<Listing, Failure> {
    let text = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_string();
    let single = [v.clone()];
    let is_playlist = v["entries"].is_array();
    let entries = v["entries"].as_array().map(|a| a.as_slice()).unwrap_or(&single);
    let mut hidden = 0;
    let mut seen = std::collections::HashSet::new();
    let tracks: Vec<Track> = entries
        .iter()
        .filter_map(|e| {
            let id = text(e, "id");
            if !valid_id(&id) {
                return None;
            }
            let title = text(e, "title");
            if title.is_empty() || title == "[Private video]" || title == "[Deleted video]" {
                hidden += 1;
                return None;
            }
            if !seen.insert(id.clone()) {
                return None;
            }
            let channel = if e["channel"].is_string() { text(e, "channel") } else { text(e, "uploader") };
            let n = naming::resolve(&title, &text(e, "track"), &text(e, "artist"), &text(e, "album"), &channel);
            Some(Track { id, artist: n.artist, title: n.title, album: n.album, seconds: e["duration"].as_f64(), cover: String::new() })
        })
        .collect();
    if tracks.is_empty() {
        return Err("No playable videos found. The playlist may be private or empty.".to_string().into());
    }
    let title = text(v, "title");
    Ok(Listing { title: if title.is_empty() { "Playlist".into() } else { title }, is_playlist, hidden, tracks })
}

/// Turns yt-dlp's output into one plain sentence, keeping its own words as detail.
pub fn explain(stderr: &str) -> Failure {
    let detail = stderr.lines().filter(|l| l.starts_with("ERROR")).last().unwrap_or(stderr.trim()).to_string();
    let low = detail.to_lowercase().replace('’', "'");
    let has = |words: &[&str]| words.iter().any(|w| low.contains(w));
    let message = if has(&["private video", "video is private"]) {
        "This video is private."
    } else if has(&["not a bot"]) {
        "YouTube is asking for proof that you're not a robot. Wait an hour or so, then retry."
    } else if has(&["confirm your age", "age-restricted", "inappropriate for some users"]) {
        "This video is age-restricted, and YouTube only plays it to signed-in adults."
    } else if has(&["in your country", "from your location", "geo restrict"]) {
        "This video isn't available in your country."
    } else if has(&["members-only", "join this channel"]) {
        "This video is only for members of the channel."
    } else if has(&["premium members", "requires payment", "music premium"]) {
        "This video needs YouTube Premium."
    } else if has(&["live event will begin", "premieres in"]) {
        "This video hasn't premiered yet."
    } else if has(&["playlist does not exist"]) {
        "That playlist doesn't exist, or it's private."
    } else if has(&["getaddrinfo", "failed to resolve", "timed out", "connection", "network is unreachable", "unreachable host"]) {
        "Can't reach YouTube. Check your internet connection, then retry."
    } else if has(&["no space left"]) {
        "The disk is full."
    } else if has(&["429", "too many requests", "rate-limit"]) {
        "YouTube is limiting downloads from your connection. Wait an hour or so, then retry."
    } else if has(&["video unavailable", "video is unavailable", "is not available", "no longer available", "been removed", "been terminated", "404"]) {
        "This video isn't available anymore."
    } else {
        "YouTube didn't deliver this one. If it keeps happening, open Settings and check for a yt-dlp update."
    };
    Failure { message: message.into(), detail }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_youtube_links() {
        for ok in ["https://music.youtube.com/playlist?list=x", "youtu.be/lXc8EHmFXOM", " http://www.youtube.com/watch?v=1 "] {
            assert!(check_link(ok).is_ok(), "{ok}");
        }
        for bad in ["https://example.com/youtube.com", "https://youtube.com.evil.net/", "file:///c:/x", "https://a@evil.net", "", "--exec"] {
            assert!(check_link(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn listings() {
        let l = parse_listing(&json!({"title": "Сет", "entries": [
            {"id": "aaaaaaaaaaa", "title": "Тоше Проески - Студена (Official Video)", "channel": "Label", "duration": 200},
            {"id": "aaaaaaaaaaa", "title": "again"},
            {"id": "bbbbbbbbbbb", "title": "[Private video]"},
            {"id": "PLnotavideo", "title": null},
            {"id": "short", "title": "x"}, null
        ]})).unwrap();
        assert_eq!((l.tracks.len(), l.hidden, l.is_playlist), (1, 2, true));
        assert_eq!((l.tracks[0].artist.as_str(), l.tracks[0].title.as_str()), ("Тоше Проески", "Студена"));
        let one = parse_listing(&json!({"id": "aaaaaaaaaaa", "title": "T", "channel": "C"})).unwrap();
        assert!(!one.is_playlist);
        assert!(parse_listing(&json!({"entries": []})).is_err());
    }

    #[test]
    fn errors_are_explained() {
        let f = explain("WARNING: x\nERROR: [youtube] abc: Sign in to confirm you’re not a bot. Use --cookies\n");
        assert!(f.message.contains("robot") && f.detail.starts_with("ERROR"));
        assert!(explain("ERROR: The uploader has not made this video available in your country").message.contains("country"));
        assert!(explain("ERROR: something new").message.contains("Settings"));
    }
}
