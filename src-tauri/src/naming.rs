//! Turns a YouTube title into an artist and a title, and those into a file name.

use regex::Regex;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Default, serde::Serialize)]
pub struct Names {
    pub artist: String,
    pub title: String,
    pub album: String,
}

/// Any one of these marks a bracket as clutter, if the other words are clutter too.
const NOISE: &[&str] = &[
    "official", "video", "audio", "lyrics", "lyric", "visualizer", "visualiser", "videoclip", "clip", "hd", "hq",
    "uhd", "4k", "8k", "1080p", "720p", "mv", "oficial", "officiel", "offizielles", "letra", "tekst", "spot",
    "официальное", "официальный", "официальная", "официјално", "официјален", "официјална", "официален",
    "официално", "видео", "видеоклип", "клип", "аудио", "спот", "текст", "премьера", "премиера",
];
/// Clutter only next to a word from NOISE: "(Remastered)" or "(2011)" alone stays.
const FILLER: &[&str] = &[
    "music", "with", "in", "the", "and", "new", "full", "remastered", "remaster", "quality", "high", "version", "m",
    "v", "original", "song", "on", "screen", "музыкальное", "музички", "со", "с",
];

static GROUP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[(\[{【]([^()\[\]{}【】]*)[)\]}】]").unwrap());
static TAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)[\s\-–—|•:,/]+(?:official\s+(?:(?:music|lyrics?|hd|4k)\s+)*(?:video|audio|visuali[sz]er|clip)",
        r"|(?:music|lyrics?)\s+video|(?:with\s+)?lyrics|hd|hq|4k",
        r"|официальное\s+видео|официальный\s+клип|официјално\s+видео|официјален\s+спот|официално\s+видео)\s*$"
    ))
    .unwrap()
});
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
static SEPARATOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+[-–—]\s+").unwrap());

/// "Artist- Title" and "Artist -Title".
static HALF_SPACED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+[-–—]|[-–—]\s+").unwrap());

fn is_noise(group: &str) -> bool {
    let lower = group.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let year = |w: &str| w.len() == 4 && w.chars().all(|c| c.is_ascii_digit());
    words.iter().any(|w| NOISE.contains(w)) && words.iter().all(|w| NOISE.contains(w) || FILLER.contains(w) || year(w))
}

fn tidy(s: &str) -> String {
    SPACES.replace_all(s, " ").trim_matches(|c: char| c.is_whitespace() || "-–—|•:,".contains(c)).to_string()
}

/// Removes "(Official Video)", "[Lyrics]", a trailing "HD" and the like.
/// Remix and edit names stay, because one unknown word keeps the whole bracket.
pub fn clean_title(raw: &str) -> String {
    let mut s = GROUP
        .replace_all(raw, |c: &regex::Captures| if is_noise(&c[1]) { " ".to_string() } else { c[0].to_string() })
        .into_owned();
    while let Some(m) = TAIL.find(&s) {
        s.truncate(m.start());
    }
    let s = tidy(&s);
    if s.is_empty() {
        tidy(raw)
    } else {
        s
    }
}

fn unquote(s: &str) -> &str {
    for (a, b) in [('"', '"'), ('“', '”'), ('„', '“'), ('«', '»'), ('\'', '\'')] {
        if let Some(inner) = s.strip_prefix(a).and_then(|r| r.strip_suffix(b)) {
            if !inner.is_empty() && !inner.contains([a, b]) {
                return inner;
            }
        }
    }
    s
}

/// "Tose Proeski-Cija si": a dash without spaces separates only when the left side
/// reads like a full name, so "Jay-Z" and "T-Pain Mix" stay whole.
fn tight_dash(s: &str) -> Option<(usize, usize)> {
    let mut dashes = s.match_indices(['-', '–', '—']);
    let (at, dash) = dashes.next()?;
    if dashes.next().is_some() {
        return None;
    }
    let (left, right) = (&s[..at], &s[at + dash.len()..]);
    let capital = |w: &str| w.chars().next().is_some_and(char::is_uppercase);
    let name = left.split_whitespace().count() >= 2 && left.split_whitespace().all(capital);
    (name && capital(right)).then_some((at, at + dash.len()))
}

pub fn split_artist(s: &str) -> Option<(String, String)> {
    let (from, to) = SEPARATOR
        .find(s)
        .or_else(|| HALF_SPACED.find(s))
        .map(|m| (m.start(), m.end()))
        .or_else(|| tight_dash(s))?;
    let (artist, title) = (tidy(&s[..from]), tidy(&s[to..]));
    (!artist.is_empty() && !title.is_empty()).then(|| (artist, unquote(&title).to_string()))
}

fn channel_artist(channel: &str) -> String {
    let c = channel.trim();
    c.strip_suffix(" - Topic").or_else(|| c.strip_suffix("VEVO")).unwrap_or(c).trim().to_string()
}

/// Works out artist and title from what YouTube knows about a video.
///
/// The song tag is trusted only when it equals the video title. A remix upload
/// can carry the original song's tag, and using that would lose the remix name.
pub fn resolve(video_title: &str, track: &str, artist: &str, album: &str, channel: &str) -> Names {
    let song = channel.ends_with(" - Topic") || (!track.is_empty() && track.trim().eq_ignore_ascii_case(video_title.trim()));
    let title = clean_title(video_title);
    let fallback = if artist.trim().is_empty() { channel_artist(channel) } else { artist.trim().to_string() };
    let (artist, title) = if song {
        (fallback, title)
    } else {
        split_artist(&title).unwrap_or((fallback, title))
    };
    Names { artist, title, album: if song { album.trim().to_string() } else { String::new() } }
}

pub const DEFAULT_TEMPLATE: &str = "{artist} - {title}";

pub fn check_template(template: &str) -> Result<(), String> {
    if !template.contains("{title}") {
        return Err("The file name needs {title}, or every track would get the same name.".into());
    }
    let rest = template.replace("{artist}", "").replace("{title}", "").replace("{album}", "");
    if rest.contains(['{', '}']) {
        return Err("Only {artist}, {title} and {album} can be used.".into());
    }
    if let Some(c) = rest.chars().find(|c| "<>:\"/\\|?*".contains(*c)) {
        return Err(format!("A file name can't contain {c}."));
    }
    Ok(())
}

/// File name without extension.
pub fn file_stem(template: &str, n: &Names) -> String {
    // One pass, so a title that itself contains "{artist}" is left alone.
    static FIELD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{(artist|title|album)\}").unwrap());
    static EMPTY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(\s*\)|\[\s*\]").unwrap());
    static DOUBLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s-(\s+-)+\s").unwrap());
    let s = FIELD.replace_all(template, |c: &regex::Captures| {
        match &c[1] {
            "artist" => &n.artist,
            "title" => &n.title,
            _ => &n.album,
        }
        .clone()
    });
    // Only a missing field leaves these behind.
    let s = if n.artist.is_empty() || n.album.is_empty() {
        let s = EMPTY.replace_all(&s, " ");
        tidy(&DOUBLE.replace_all(&s, " - "))
    } else {
        s.into_owned()
    };
    safe_name(&s)
}

/// Makes text usable as one file or folder name. Windows' rules apply on a Mac too:
/// its own are looser, and USB sticks for CDJs follow Windows'.
pub fn safe_name(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '/' | '\\' | '|' => out.push('-'),
            ':' => out.push_str(" - "),
            '"' => out.push('\''),
            '<' | '>' | '?' | '*' => {}
            // Invisible marks YouTube titles sometimes carry.
            '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}' => {}
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    let out = SPACES.replace_all(&out, " ").trim_matches([' ', '.']).to_string();
    if out.is_empty() {
        return "Untitled".into();
    }
    // Names Windows reserves for devices, with or without an extension.
    let base = out.split('.').next().unwrap_or("").trim().to_uppercase();
    let numbered = |p: &str| base.strip_prefix(p).is_some_and(|n| n.len() == 1 && n != "0" && n.as_bytes()[0].is_ascii_digit());
    if ["CON", "PRN", "AUX", "NUL"].contains(&base.as_str()) || numbered("COM") || numbered("LPT") {
        return format!("_{out}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clutter_goes_and_versions_stay() {
        for (raw, want) in [
            ("Daft Punk - Around The World (Official Music Video Remastered)", "Daft Punk - Around The World"),
            ("Artist - Song (Official Video) [HD]", "Artist - Song"),
            ("Artist - Song (Audio)", "Artist - Song"),
            ("Artist - Song [Lyrics]", "Artist - Song"),
            ("Artist - Song | Official Video", "Artist - Song"),
            ("Artist - Song Official Music Video HD", "Artist - Song"),
            ("Artist - Song (Official Video 2023)", "Artist - Song"),
            ("Glue (Hammer Remix)", "Glue (Hammer Remix)"),
            ("Glue (Hammer Remix) (Official Audio)", "Glue (Hammer Remix)"),
            ("Song (Official Remix)", "Song (Official Remix)"),
            ("Song (Radio Edit)", "Song (Radio Edit)"),
            ("Song (Extended Version)", "Song (Extended Version)"),
            ("Song (feat. X) (Remastered 2009)", "Song (feat. X) (Remastered 2009)"),
            ("Song (Live)", "Song (Live)"),
            ("Тоше Проески - Студена (Официјално видео)", "Тоше Проески - Студена"),
            ("Артист - Песня (Премьера клипа, 2023)", "Артист - Песня (Премьера клипа, 2023)"),
            ("Video Killed The Radio Star", "Video Killed The Radio Star"),
            ("Lyrics", "Lyrics"),
            ("(Audio)", "(Audio)"),
            ("Euphoria HDMI", "Euphoria HDMI"),
        ] {
            assert_eq!(clean_title(raw), want, "from {raw}");
        }
    }

    #[test]
    fn artist_and_title() {
        let r = |t: &str, tr: &str, a: &str, ch: &str| {
            let n = resolve(t, tr, a, "Album", ch);
            (n.artist, n.title, n.album)
        };
        let s = |a: &str, b: &str, c: &str| (a.to_string(), b.to_string(), c.to_string());
        assert_eq!(r("Glue", "Glue", "Bicep", "BICEP"), s("Bicep", "Glue", "Album"));
        // A song title with a dash is not split.
        assert_eq!(r("World - Jersey", "World - Jersey", "Prod", "Prod - Topic"), s("Prod", "World - Jersey", "Album"));
        // A remix tagged as the original song keeps its remix name.
        assert_eq!(
            r("BICEP - GLUE (Rialians On Earth Remix)", "Glue", "Bicep", "Rialians"),
            s("BICEP", "GLUE (Rialians On Earth Remix)", "")
        );
        assert_eq!(r("Some Song (Official Video)", "", "", "DaftPunkVEVO"), s("DaftPunk", "Some Song", ""));
        assert_eq!(r("Artist – \"Song\"", "", "", "Label"), s("Artist", "Song", ""));
    }

    #[test]
    fn dashes_without_proper_spaces() {
        let split = |s: &str| split_artist(s).map(|(a, t)| format!("{a}|{t}")).unwrap_or_default();
        assert_eq!(split("Tose Proeski- Soba Za Tugu"), "Tose Proeski|Soba Za Tugu");
        assert_eq!(split("Tose Proeski-Cija si"), "Tose Proeski|Cija si");
        assert_eq!(split("Toše Proeski-Mjesečina"), "Toše Proeski|Mjesečina");
        assert_eq!(split("Jay-Z - Hip-Hop"), "Jay-Z|Hip-Hop");
        for whole in ["Jay-Z", "T-Pain Mix", "Hip-Hop Is Dead", "A one-way ticket", "Around The World"] {
            assert_eq!(split(whole), "", "{whole}");
        }
    }

    #[test]
    fn names_are_legal_on_windows() {
        for (raw, want) in [
            ("AC/DC - Back In Black", "AC-DC - Back In Black"),
            ("What? <Is> *This*", "What Is This"),
            ("Title: \"Sub\"", "Title - 'Sub'"),
            ("Dots...", "Dots"),
            ("con", "_con"),
            ("COM1.live", "_COM1.live"),
            ("COMA", "COMA"),
            ("???", "Untitled"),
            ("Студена\u{200b}\t(Ремикс)", "Студена (Ремикс)"),
        ] {
            assert_eq!(safe_name(raw), want, "from {raw}");
        }
    }

    #[test]
    fn templates() {
        let n = Names { artist: "Bicep".into(), title: "Glue".into(), album: "".into() };
        assert_eq!(file_stem(DEFAULT_TEMPLATE, &n), "Bicep - Glue");
        assert_eq!(file_stem("{artist} - {album} - {title}", &n), "Bicep - Glue");
        assert_eq!(file_stem("{title} ({album})", &n), "Glue");
        let anon = Names { title: "Glue".into(), ..Default::default() };
        assert_eq!(file_stem(DEFAULT_TEMPLATE, &anon), "Glue");
        let odd = Names { artist: "A".into(), title: "{artist}".into(), album: "b".into() };
        assert_eq!(file_stem(DEFAULT_TEMPLATE, &odd), "A - {artist}");
        assert!(check_template("{artist}").is_err());
        assert!(check_template("{title} {year}").is_err());
        assert!(check_template("{artist}/{title}").unwrap_err().contains('/'));
        assert!(check_template(DEFAULT_TEMPLATE).is_ok());
    }
}
