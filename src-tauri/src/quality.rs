//! Judges whether a file holds the quality it claims.
//!
//! Lossy encoders throw away the highest sounds first: the lower the bit rate,
//! the lower the frequency where the sound stops, as if cut with a knife. Saving
//! the result again as 320 kbps or WAV can't bring those sounds back, so the cut
//! shows what the file was made from. See docs/quality-checker.md for how the
//! numbers below were measured, and what this can't tell.

use crate::history::History;
use crate::proc;
use crate::queue::{Failure, Reporter, State};
use crate::settings::lossless;
use crate::tools::Tools;
use crate::{audio, tags};
use realfft::RealFftPlanner;
use serde::Serialize;
use std::path::{Path, PathBuf};

const FRAME: usize = 4096;
const BAND_HZ: f32 = 250.0;
/// Nothing above this is looked at: a 44.1 kHz file ends at 22.05 kHz.
const TOP_HZ: f32 = 22_000.0;
/// A cut is a fall of this much within three bands, with nothing louder above it.
/// Music by itself falls about 4 dB per kHz up there.
const CUT_DB: f32 = 15.0;
const CUT_BANDS: usize = 3;
/// Cuts are looked for from here up; below it, dark recordings look alike.
const SEARCH_FROM_HZ: f32 = 10_000.0;
/// With less than this at 14 to 16 kHz there is too little treble to judge by.
const TOO_DARK_DB: f32 = -70.0;
/// Two seconds or so: anything shorter is a click, not a track.
const FEWEST_FRAMES: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// Nothing speaks against what the file claims.
    Good,
    /// Holds clearly less than it claims.
    Fake,
    /// Fits its claim, but also something lesser.
    Unsure,
    /// Known to come from YouTube, through this app.
    Youtube,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub verdict: Verdict,
    /// "MP3, 320 kbps, 44.1 kHz"
    pub claim: String,
    /// Two or three words for the list.
    pub short: String,
    /// One or two sentences.
    pub reason: String,
    /// Where the sound stops, in kHz, if it is cut.
    pub cut: Option<f32>,
    /// Level of each 250 Hz band in dB, loudest = 0, for the picture.
    pub bands: Vec<f32>,
}

/// What a file may have been made from, by where it is cut. Ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    K128,
    K160,
    K192,
    K256,
    K320,
    Full,
}

impl Level {
    fn of_cut(khz: Option<f32>) -> Level {
        match khz {
            Some(k) if k <= 17.25 => Level::K128,
            Some(k) if k <= 18.0 => Level::K160,
            Some(k) if k <= 19.0 => Level::K192,
            Some(k) if k < 20.0 => Level::K256,
            Some(k) if k <= 20.75 => Level::K320,
            _ => Level::Full,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Level::K128 => "128 kbps or less",
            Level::K160 => "160 kbps",
            Level::K192 => "192 kbps",
            Level::K256 => "256 kbps",
            Level::K320 => "320 kbps",
            Level::Full => "full quality",
        }
    }

    /// The cut an honest file of this kind may show. VBR averages wander, so the
    /// steps sit below the nominal rates.
    fn claimed(info: &audio::Info) -> Level {
        if lossless(&info.codec) {
            return Level::Full;
        }
        // Only MP3 encoders tie the cut to the rate this neatly.
        if info.codec != "mp3" {
            return if info.kbps.unwrap_or(0) >= 224 { Level::K256 } else { Level::K128 };
        }
        match info.kbps.unwrap_or(0) {
            300.. => Level::K320,
            210.. => Level::K256,
            175.. => Level::K192,
            150.. => Level::K160,
            _ => Level::K128,
        }
    }
}

pub fn run(tools: &Tools, history: &History, file: &Path, r: &Reporter<PathBuf>) -> Result<(State, PathBuf), Failure> {
    r.progress(State::Converting, 0.0);
    if !file.is_file() {
        return Err(format!("{} isn't there anymore.", file.display()).into());
    }
    let info = audio::info(tools, file, &r.stop)?.ok_or_else(|| "There is no sound in this file.".to_string())?;
    let bands = spectrum(tools, file, &info, r)?;
    let source = tags::origin(file).or_else(|| history.has_path(file).then(|| "YouTube".to_string()));
    let report = judge(&info, bands, source);
    r.update(|v| v.report = Some(report));
    Ok((State::Done, file.to_path_buf()))
}

fn judge(info: &audio::Info, bands: Vec<f32>, source: Option<String>) -> Report {
    let khz = info.rate as f32 / 1000.0;
    let format = info.codec_name();
    let claim = match (lossless(&info.codec), info.kbps) {
        (true, _) => format!("{format}, {}-bit, {khz} kHz", info.bits),
        (false, Some(k)) => format!("{format}, {k} kbps, {khz} kHz"),
        (false, None) => format!("{format}, {khz} kHz"),
    };
    let cut = find_cut(&bands);
    let (found, claimed) = (Level::of_cut(cut), Level::claimed(info));
    let dark = bands.get(56..64).is_some_and(|b| b.iter().sum::<f32>() / 8.0 < TOO_DARK_DB);
    let stops = cut.map(|c| format!("The sound stops at {c} kHz")).unwrap_or_default();

    let (verdict, short, reason) = if let Some(s) = source {
        let extra = if claimed > Level::K160 { " The bigger file can't add anything to that." } else { "" };
        let s = if s == "YouTube" { "YouTube, whose audio is usually 130 to 160 kbps".into() } else { s };
        (Verdict::Youtube, "From YouTube".into(), format!("YTMusic saved this from {s}.{extra}"))
    } else if info.rate < 44_100 {
        (Verdict::Unsure, "Low sample rate".into(), format!("At {khz} kHz a file can't hold any sound above {} kHz.", khz / 2.0))
    } else if dark && cut.is_none_or(|c| c < 16.0) {
        (Verdict::Unsure, "Can't tell".into(), "There is hardly any treble in this recording, so there is nothing to judge by.".into())
    } else if found >= claimed {
        let copy = found == Level::K320 && claimed >= Level::K256 && info.rate == 48_000;
        if copy {
            // Music shops and CDs use 44.1 kHz; video sites use 48.
            (Verdict::Unsure, "Maybe YouTube".into(), format!("{stops}, which fits {}. But so does YouTube's audio, and 48 kHz is what video sites use; music shops sell 44.1 kHz.", found.name()))
        } else if found == Level::Full {
            (Verdict::Good, "Good".into(), "The treble goes all the way up, with no sign of compression.".into())
        } else {
            (Verdict::Good, "Good".into(), format!("{stops}, as it should at this bit rate."))
        }
    } else if claimed == Level::Full && found == Level::K320 {
        (Verdict::Unsure, "Maybe from 320".into(), format!("{stops}, as in 320 kbps MP3s and YouTube audio. A few real lossless recordings look like this too."))
    } else if claimed != Level::Full && claimed as u8 - found as u8 == 1 {
        (Verdict::Unsure, "A bit low".into(), format!("{stops}, more like {}. Some encoders do that by themselves, so this may still be fine.", found.name()))
    } else {
        (Verdict::Fake, format!("Likely {}", found.name()), format!("{stops}. This was most likely made from a file of {}, and saving it bigger didn't bring anything back.", found.name()))
    };
    Report { verdict, claim, short, reason, cut, bands }
}

/// Where the sound is cut off, in kHz. Looks from the top down, so the first fall
/// found is the end of everything audible.
fn find_cut(bands: &[f32]) -> Option<f32> {
    let from = (SEARCH_FROM_HZ / BAND_HZ) as usize;
    let mut above = f32::MIN;
    for i in (from..bands.len().saturating_sub(CUT_BANDS)).rev() {
        above = above.max(bands[i + CUT_BANDS]);
        if bands[i] - above >= CUT_DB {
            return Some((i + 1) as f32 * BAND_HZ / 1000.0);
        }
    }
    None
}

/// The loud end (95th percentile) of each band over the louder 70% of the track.
/// Treble comes in short bursts; an average would mostly measure the gaps.
fn spectrum(tools: &Tools, file: &Path, info: &audio::Info, r: &Reporter<PathBuf>) -> Result<Vec<f32>, Failure> {
    let rate = info.rate as f32;
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FRAME);
    let window: Vec<f32> = (0..FRAME).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FRAME as f32).cos()).collect();
    let count = (TOP_HZ.min(rate / 2.0) / BAND_HZ) as usize;
    let total = info.seconds.unwrap_or(0.0) * info.rate as f64 / FRAME as f64;
    let mut frames: Vec<Vec<f32>> = Vec::new();

    let mut cmd = tools.ffmpeg_cmd();
    cmd.arg("-i").arg(file).args(["-map", "0:a:0", "-ac", "1", "-f", "f32le", "-"]);
    let done = proc::run_with(&mut cmd, &r.stop, |out| {
        let mut raw = vec![0u8; FRAME * 4];
        let (mut time, mut freq) = (fft.make_input_vec(), fft.make_output_vec());
        while out.read_exact(&mut raw).is_ok() {
            for ((t, b), w) in time.iter_mut().zip(raw.chunks_exact(4)).zip(&window) {
                *t = f32::from_le_bytes([b[0], b[1], b[2], b[3]]) * w;
            }
            // Fails only on wrong buffer sizes, and these come from the plan itself.
            fft.process(&mut time, &mut freq).unwrap();
            let mut bands = vec![0f32; count];
            for (bin, v) in freq.iter().enumerate() {
                if let Some(b) = bands.get_mut((bin as f32 * rate / FRAME as f32 / BAND_HZ) as usize) {
                    *b += v.norm_sqr();
                }
            }
            frames.push(bands);
            if total > 0.0 {
                r.progress(State::Converting, frames.len() as f64 / total * 100.0);
            }
        }
    })
    .map_err(|e| e.to_string())?;
    if r.stop.is_stopped() {
        return Err(String::new().into());
    }
    if frames.len() < FEWEST_FRAMES {
        return Err(if done.ok { "This is too short to judge.".to_string().into() } else {
            Failure { message: "This file can't be read. It may be damaged.".into(), detail: done.stderr }
        });
    }
    let loudness = |f: &Vec<f32>| f.iter().take(40).skip(4).sum::<f32>();
    frames.sort_by(|a, b| loudness(b).total_cmp(&loudness(a)));
    frames.truncate(frames.len() * 7 / 10);
    let mut levels: Vec<f32> = (0..count)
        .map(|b| {
            let mut v: Vec<f32> = frames.iter().map(|f| f[b]).collect();
            let at = (v.len() - 1) * 95 / 100;
            10.0 * (*v.select_nth_unstable_by(at, f32::total_cmp).1 + 1e-12).log10()
        })
        .collect();
    let top = levels.iter().copied().fold(f32::MIN, f32::max);
    levels.iter_mut().for_each(|v| *v = ((*v - top) * 10.0).round() / 10.0);
    Ok(levels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proc::Stop;
    use crate::queue::{Queue, View};
    use std::sync::{mpsc::channel, Arc, Mutex};
    use std::time::Duration;

    fn check(tools: &Arc<Tools>, history: &Arc<History>, files: Vec<PathBuf>) -> Vec<View> {
        let (tx, rx) = channel::<View>();
        let tx = Mutex::new(tx);
        let (t, h) = (tools.clone(), history.clone());
        let q = Queue::start(4, Arc::new(move |v| { let _ = tx.lock().unwrap().send(v); }), move |f: &PathBuf, r| run(&t, &h, f, r));
        let n = files.len();
        q.add(files.into_iter().map(|f| { let id = f.to_string_lossy().into_owned(); (f, View::new("checks", id, String::new(), String::new(), None)) }).collect());
        let mut out = vec![];
        while out.len() < n {
            let v = rx.recv_timeout(Duration::from_secs(60)).unwrap();
            if !matches!(v.state, State::Waiting | State::Converting) { out.push(v); }
        }
        out
    }

    /// Noise has every frequency, so whatever is missing afterwards, the encoder removed.
    /// Stereo on purpose: 128 kbps spent on one channel keeps its treble up to 20 kHz.
    #[test]
    fn sees_through_bigger_copies() {
        let d = crate::files::test_dir("quality");
        let tools = Arc::new(crate::tools::test_tools(&d.join("data")));
        let history = Arc::new(History::open(d.join("history.json")).unwrap());
        let make = |input: Option<&PathBuf>, name: &str, args: &[&str]| {
            let p = d.join(name);
            let mut c = tools.ffmpeg_cmd();
            match input {
                Some(i) => { c.arg("-i").arg(i); }
                None => { c.args(["-f", "lavfi", "-i", "anoisesrc=color=pink:duration=6:sample_rate=44100:amplitude=0.6:seed=1", "-ac", "2"]); }
            }
            c.args(args).arg(&p);
            let r = proc::run(&mut c, &Stop::default(), |_| {}).unwrap();
            assert!(r.ok, "{name}: {}", r.stderr);
            p
        };
        let mp3 = |rate| ["-c:a", "libmp3lame", "-b:a", rate];
        let real = make(None, "real.wav", &[]);
        let m128 = make(Some(&real), "128.mp3", &mp3("128k"));
        let m192 = make(Some(&real), "192.mp3", &mp3("192k"));
        let m320 = make(Some(&real), "320.mp3", &mp3("320k"));
        let files = vec![
            make(Some(&m128), "128 as 320.mp3", &mp3("320k")), make(Some(&m128), "128 as.wav", &[]),
            make(Some(&m192), "192 as.flac", &["-sample_fmt", "s16"]), make(Some(&m320), "320 as.wav", &[]),
            make(None, "tiny.wav", &["-t", "0.3"]), real, m128, m192, m320,
        ];
        for v in check(&tools, &history, files) {
            let name = Path::new(&v.id).file_name().unwrap().to_string_lossy().into_owned();
            if name == "tiny.wav" {
                assert!(v.error.contains("too short"), "{v:?}");
                continue;
            }
            let r = v.report.unwrap();
            println!("{name}: {:?} {} | {} | {:?}", r.verdict, r.short, r.claim, r.cut);
            let want = match name.as_str() {
                "128 as 320.mp3" | "128 as.wav" | "192 as.flac" => Verdict::Fake,
                "320 as.wav" => Verdict::Unsure,
                _ => Verdict::Good,
            };
            assert_eq!(r.verdict, want, "{name}: {}", r.reason);
        }
        std::fs::remove_dir_all(d).unwrap();
    }

    /// Prints verdicts for real music: set YTMUSIC_LIBRARY to a folder. Reads only.
    #[test]
    #[ignore = "needs a music library"]
    fn survey_library() {
        let d = crate::files::test_dir("survey");
        let tools = Arc::new(crate::tools::test_tools(&d.join("data")));
        let history = Arc::new(History::open(d.join("history.json")).unwrap());
        let all: Vec<PathBuf> = walkdir::WalkDir::new(std::env::var("YTMUSIC_LIBRARY").unwrap()).sort_by_file_name().into_iter().flatten().map(|e| e.into_path()).collect();
        for ext in ["mp3", "flac"] {
            let of: Vec<PathBuf> = all.iter().filter(|p| p.extension().is_some_and(|e| e == ext)).cloned().collect();
            for v in check(&tools, &history, of.iter().step_by((of.len() / 100).max(1)).cloned().collect()) {
                match v.report {
                    Some(r) => println!("{ext}\t{:?}\t{}\t{}\t{:?}", r.verdict, r.short, r.claim, r.cut),
                    None => println!("{ext}\tERROR\t{}\t{}\t", v.error, v.detail),
                }
            }
        }
        std::fs::remove_dir_all(d).unwrap();
    }
}
