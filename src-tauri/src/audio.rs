//! Reading audio files and turning them into other formats, through FFmpeg.

use crate::proc::{self, Stop};
use crate::queue::Failure;
use crate::settings::{lossless, Format, Quality};
use crate::tools::Tools;
use serde_json::Value;
use std::path::Path;

/// Bit rate when something other than AAC has to become M4A: the rate Apple
/// uses for its own store files.
const AAC_BITRATE: &str = "256k";

#[derive(Debug, Default, Clone)]
pub struct Info {
    pub codec: String,
    pub seconds: Option<f64>,
    /// More than 16 bits of real detail, worth keeping in FLAC and WAV.
    pub hi_res: bool,
    pub bits: u32,
    pub rate: u32,
    /// Of the sound alone where the file says so, else of the whole file.
    pub kbps: Option<u32>,
    pub artist: String,
    pub title: String,
    pub album: String,
}

impl Info {
    /// The codec as people write it.
    pub fn codec_name(&self) -> String {
        match self.codec.as_str() {
            "opus" => "Opus".into(),
            "vorbis" => "Vorbis".into(),
            c if c.starts_with("pcm_") => "WAV/AIFF".into(),
            c => c.to_uppercase(),
        }
    }
}

fn tool_failed(message: &str, stderr: &str) -> Failure {
    Failure { message: message.into(), detail: stderr.trim().to_string() }
}

fn started(e: std::io::Error) -> Failure {
    Failure { message: "A bundled tool could not be started. Installing YTMusic again should fix it.".into(), detail: e.to_string() }
}

/// Returns None if the file has no sound in it.
pub fn info(tools: &Tools, file: &Path, stop: &Stop) -> Result<Option<Info>, Failure> {
    let mut out = String::new();
    let r = proc::run(
        tools.ffprobe_cmd().args(["-of", "json", "-show_format", "-show_streams", "-i"]).arg(file),
        stop,
        |l| out.push_str(l),
    )
    .map_err(started)?;
    let v: Value = serde_json::from_str(&out).unwrap_or_default();
    if !r.ok {
        return Err(tool_failed("This file can't be read. It may be damaged, or not an audio or video file.", &r.stderr));
    }
    let empty = vec![];
    let Some(a) = v["streams"].as_array().unwrap_or(&empty).iter().find(|s| s["codec_type"] == "audio") else {
        return Ok(None);
    };
    let codec = a["codec_name"].as_str().unwrap_or("").to_string();
    // ffprobe gives some of these as text and some as numbers.
    let num = |v: &Value| v.as_f64().or_else(|| v.as_str()?.parse().ok());
    let bits = num(&a["bits_per_raw_sample"]).unwrap_or(0.0).max(num(&a["bits_per_sample"]).unwrap_or(0.0));
    // Ogg and Opus keep their tags on the stream, everything else on the file.
    let tag = |name: &str| {
        [&v["format"]["tags"], &a["tags"]]
            .iter()
            .filter_map(|t| t.as_object())
            .flat_map(|t| t.iter())
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .and_then(|(_, v)| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string()
    };
    Ok(Some(Info {
        seconds: num(&v["format"]["duration"]).or_else(|| num(&a["duration"])),
        hi_res: lossless(&codec) && bits > 16.0,
        bits: bits as u32,
        rate: num(&a["sample_rate"]).unwrap_or(0.0) as u32,
        kbps: num(&a["bit_rate"]).or_else(|| num(&v["format"]["bit_rate"])).map(|b| (b / 1000.0).round() as u32),
        artist: tag("artist"),
        title: tag("title"),
        album: tag("album"),
        codec,
    }))
}

/// Writes the first audio track of `input` to `output`, without any tags.
pub fn transcode(
    tools: &Tools,
    input: &Path,
    output: &Path,
    info: &Info,
    format: Format,
    quality: Quality,
    stop: &Stop,
    progress: impl Fn(f64),
) -> Result<(), Failure> {
    let mut c = tools.ffmpeg_cmd();
    c.args(["-progress", "pipe:1", "-nostats", "-i"]).arg(input);
    c.args(["-map", "0:a:0", "-map_metadata", "-1", "-map_chapters", "-1"]);
    match format {
        Format::Mp3 => {
            c.args(["-c:a", "libmp3lame"]);
            match quality {
                Quality::V0 => c.args(["-q:a", "0"]),
                Quality::K320 => c.args(["-b:a", "320k"]),
                Quality::K256 => c.args(["-b:a", "256k"]),
                Quality::K192 => c.args(["-b:a", "192k"]),
            };
        }
        Format::M4a if info.codec == "aac" => {
            c.args(["-c:a", "copy", "-movflags", "+faststart"]);
        }
        Format::M4a => {
            c.args(["-c:a", "aac", "-b:a", AAC_BITRATE, "-movflags", "+faststart"]);
        }
        // Without a set depth FFmpeg stores decoded lossy audio as 24-bit FLAC: bigger, not better.
        Format::Flac => {
            c.args(["-c:a", "flac", "-sample_fmt", if info.hi_res { "s32" } else { "s16" }]);
        }
        Format::Wav => {
            // rf64 only takes over past 4 GB, where a plain WAV header would overflow.
            c.args(["-c:a", if info.hi_res { "pcm_s24le" } else { "pcm_s16le" }, "-rf64", "auto", "-bitexact"]);
        }
    }
    c.arg(output);
    let r = proc::run(&mut c, stop, |l| {
        if let (Some(us), Some(total)) = (l.strip_prefix("out_time_us=").and_then(|v| v.parse::<f64>().ok()), info.seconds) {
            progress(us / 1e6 / total * 100.0);
        }
    })
    .map_err(started)?;
    if !r.ok {
        return Err(tool_failed("Converting failed. The file may be damaged, or the disk full.", &r.stderr));
    }
    Ok(())
}

/// Cuts a YouTube thumbnail down to the square cover in its middle.
pub fn square_cover(tools: &Tools, input: &Path, output: &Path, stop: &Stop) -> Result<(), Failure> {
    // 4:3 thumbnails carry a 16:9 picture with black bars above and below, so
    // only the middle three quarters of their height are picture.
    let side = "if(lt(iw/ih,1.4)*gt(iw/ih,1.2),ih*3/4,min(iw,ih))";
    let r = proc::run(
        tools.ffmpeg_cmd().arg("-i").arg(input).args(["-vf", &format!("crop='{side}':'{side}'"), "-frames:v", "1", "-q:v", "2"]).arg(output),
        stop,
        |_| {},
    )
    .map_err(started)?;
    if !r.ok {
        return Err(tool_failed("The cover picture could not be prepared.", &r.stderr));
    }
    Ok(())
}
