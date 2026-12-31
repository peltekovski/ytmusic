//! Searches YouTube Music.
//!
//! This asks the same address the YouTube Music website does, because one reply
//! holds artist, album, length and cover for 20 tracks in under a second; a yt-dlp
//! lookup takes about 5 seconds for each track (both measured on 2026-12-31). It is
//! not a documented service, so if its answer can't be understood, yt-dlp's own
//! search takes over, which gives titles only.

use crate::naming;
use crate::proc::{self, Stop};
use crate::queue::Failure;
use crate::source::{explain, valid_id, Track};
use crate::tools::{agent, Tools};
use serde::Serialize;
use serde_json::{json, Value};

const ADDRESS: &str = "https://music.youtube.com/youtubei/v1/search?prettyPrint=false";
/// The website's own version stamp and its codes for the Songs and Videos tabs.
const CLIENT_VERSION: &str = "1.20261201.01.00";
const SONGS: &str = "EgWKAQIIAWoKEAkQBRAKEAMQBA==";
const VIDEOS: &str = "EgWKAQIQAWoKEAkQBRAKEAMQBA==";
/// One page of the website's results, so that both ways give the same amount.
const PAGE: &str = "1:20";

#[derive(Debug, Serialize)]
pub struct Page {
    pub tracks: Vec<Track>,
    /// Hand back to get the next page.
    pub more: Option<String>,
    /// Results came from yt-dlp, without artist and length.
    pub basic: bool,
}

pub fn search(tools: &Tools, query: &str, videos: bool, more: Option<String>) -> Result<Page, Failure> {
    let first = more.is_none();
    match ask(query, videos, more) {
        Ok(page) => Ok(page),
        // The next page only exists on the website's side.
        Err(e) if !first => Err(Failure { message: "More results could not be loaded. Try again.".into(), detail: e }),
        Err(e) => through_ytdlp(tools, query, videos).map_err(|f| Failure { detail: format!("{e}; {}", f.detail), ..f }),
    }
}

fn ask(query: &str, videos: bool, more: Option<String>) -> Result<Page, String> {
    let mut body = json!({"context": {"client": {"clientName": "WEB_REMIX", "clientVersion": CLIENT_VERSION, "hl": "en"}}});
    match more {
        Some(token) => body["continuation"] = json!(token),
        None => {
            body["query"] = json!(query);
            body["params"] = json!(if videos { VIDEOS } else { SONGS });
        }
    }
    let reply: Value = agent()
        .post(ADDRESS)
        .header("Origin", "https://music.youtube.com")
        .send_json(&body)
        .and_then(|mut r| r.body_mut().read_json())
        .map_err(|e| e.to_string())?;
    parse(&reply, videos)
}

/// Every value stored under `key`, at any depth: the layout around the results changes often.
fn all<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(m) => {
            for (k, v) in m {
                if k == key {
                    out.push(v);
                }
                all(v, key, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|v| all(v, key, out)),
        _ => {}
    }
}

fn parse(reply: &Value, videos: bool) -> Result<Page, String> {
    let find = |v, key| {
        let mut out = Vec::new();
        all(v, key, &mut out);
        out
    };
    let rows = find(reply, "musicResponsiveListItemRenderer");
    let tracks: Vec<Track> = rows.iter().filter_map(|r| track(r, videos)).collect();
    if tracks.is_empty() && (!rows.is_empty() || (reply["contents"].is_null() && reply["continuationContents"].is_null())) {
        return Err("YouTube Music's search answered in an unknown form".into());
    }
    let token = find(reply, "continuation").into_iter().find_map(Value::as_str);
    let token = token.or_else(|| find(reply, "continuationCommand").into_iter().find_map(|c| c["token"].as_str()));
    Ok(Page { more: token.filter(|_| !tracks.is_empty()).map(String::from), tracks, basic: false })
}

fn track(row: &Value, videos: bool) -> Option<Track> {
    let id = row["playlistItemData"]["videoId"].as_str().filter(|id| valid_id(id))?;
    let column = |n: usize| -> String {
        let runs = row["flexColumns"][n]["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"].as_array();
        runs.map(|r| r.iter().filter_map(|x| x["text"].as_str()).collect()).unwrap_or_default()
    };
    let title = column(0);
    // "Artist • Album • 4:30" for songs, "Channel • 35M views • 6:39" for videos.
    let line = column(1);
    let parts: Vec<&str> = line.split(" • ").collect();
    let seconds = parts.last().and_then(|t| seconds(t));
    let artist = parts.first().filter(|_| parts.len() > 1).copied().unwrap_or("");
    let n = if videos {
        naming::resolve(&title, "", "", "", artist)
    } else {
        let album = if parts.len() > 2 { parts[1] } else { "" };
        naming::resolve(&title, &title, artist, album, "")
    };
    let covers = row["thumbnail"]["musicThumbnailRenderer"]["thumbnail"]["thumbnails"].as_array();
    let cover = covers.and_then(|c| c.last()).and_then(|c| c["url"].as_str()).unwrap_or("").to_string();
    Some(Track { id: id.into(), artist: n.artist, title: n.title, album: n.album, seconds, cover })
}

fn seconds(clock: &str) -> Option<f64> {
    let parts: Vec<u32> = clock.split(':').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
    (parts.len() >= 2).then(|| parts.iter().fold(0, |sum, p| sum * 60 + p) as f64)
}

fn through_ytdlp(tools: &Tools, query: &str, videos: bool) -> Result<Page, Failure> {
    let coded: String = query.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let link = format!("https://music.youtube.com/search?q={coded}#{}", if videos { "videos" } else { "songs" });
    let work = tools.work_dir()?;
    let mut out = String::new();
    let r = proc::run(
        tools.ytdlp_cmd(&work).args(["--flat-playlist", "--playlist-items", PAGE, "-J", "--", &link]),
        &Stop::default(),
        |l| out.push_str(l),
    )
    .map_err(|e| e.to_string())?;
    if !r.ok {
        return Err(explain(&r.stderr));
    }
    let v: Value = serde_json::from_str(&out).map_err(|e| format!("yt-dlp gave an answer that can't be read: {e}"))?;
    let none = vec![];
    let tracks = v["entries"].as_array().unwrap_or(&none).iter().filter_map(|e| {
        let id = e["id"].as_str().filter(|id| valid_id(id))?;
        let n = naming::resolve(e["title"].as_str()?, "", "", "", "");
        Some(Track { id: id.into(), artist: n.artist, title: n.title, album: String::new(), seconds: None, cover: String::new() })
    });
    Ok(Page { tracks: tracks.collect(), more: None, basic: true })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_rows_and_notices_a_changed_layout() {
        let row = |cols: [&str; 2]| json!({"musicResponsiveListItemRenderer": {
            "playlistItemData": {"videoId": "lXc8EHmFXOM"},
            "flexColumns": cols.map(|c| json!({"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": c}]}}}))
        }});
        let p = parse(&json!({"contents": [row(["World - Jersey", "A, B & C • Album • 1:02:03"])], "x": {"continuation": "tok"}}), false).unwrap();
        let t = &p.tracks[0];
        assert_eq!((t.artist.as_str(), t.title.as_str(), t.album.as_str(), t.seconds), ("A, B & C", "World - Jersey", "Album", Some(3723.0)));
        assert_eq!(p.more.as_deref(), Some("tok"));
        let v = parse(&json!({"contents": [row(["BICEP - GLUE (X Remix) (Official Video)", "Label • 3M views • 6:39"])]}), true).unwrap();
        assert_eq!((v.tracks[0].artist.as_str(), v.tracks[0].title.as_str()), ("BICEP", "GLUE (X Remix)"));
        assert!(parse(&json!({"contents": {}}), false).unwrap().tracks.is_empty());
        assert!(parse(&json!({"other": 1}), false).is_err());
        assert!(parse(&json!({"contents": [{"musicResponsiveListItemRenderer": {}}]}), false).is_err());
    }

    #[test]
    #[ignore = "network"]
    fn real_search_and_fallback() {
        for (q, videos) in [("Тоше Проески", false), ("bicep glue remix", true)] {
            let one = ask(q, videos, None).unwrap();
            assert!(one.tracks.len() >= 10 && one.tracks.iter().all(|t| !t.artist.is_empty() && t.seconds.is_some()), "{one:?}");
            let two = ask(q, videos, one.more.clone()).unwrap();
            assert!(!two.tracks.is_empty() && two.tracks[0].id != one.tracks[0].id);
        }
        let d = crate::files::test_dir("search");
        let basic = through_ytdlp(&crate::tools::test_tools(&d), "Тоше Проески", false).unwrap();
        assert!(basic.basic && basic.tracks.len() >= 5, "{basic:?}");
        std::fs::remove_dir_all(d).unwrap();
    }
}
