# YTMusic

A free, open-source app for building a DJ library, for Windows and Mac.

- **Download** tracks, albums and playlists from YouTube and YouTube Music, with clean
  file names, tags and cover art. Nothing is ever downloaded twice or overwritten.
- **Search** YouTube Music from inside the app.
- **Convert** audio and video files to MP3, M4A, FLAC or WAV.
- **Check quality**: see whether a 320 or a WAV really is one, or a smaller file saved bigger.

![The Check quality screen](docs/check-quality.png)

## Get it

**Windows 10 or 11:** download the
[installer](https://github.com/peltekovski/ytmusic-releases/releases/latest). It isn't
code-signed, so Windows asks once: choose **More info**, then **Run anyway**. New versions
install from inside the app.

**Mac:** build it yourself, in six steps you can copy and paste:
[BUILDING.md](BUILDING.md). It works on Apple silicon and Intel.

**Source code:** `git clone https://github.com/peltekovski/ytmusic.git`, or
[download it as a ZIP](https://github.com/peltekovski/ytmusic/archive/refs/heads/main.zip).

## Licence

[MIT](LICENSE): use it, change it and share it. What it's built on is in
[THIRD-PARTY.md](THIRD-PARTY.md). Found a problem?
[Open an issue](https://github.com/peltekovski/ytmusic/issues).

Download only what you have the right to. YTMusic isn't connected to YouTube or Google.

# For developers

Rust and Tauri v2 with a plain web UI that needs no build step. Building and testing are
in [BUILDING.md](BUILDING.md).

## Release

Windows installers are at
[ytmusic-releases](https://github.com/peltekovski/ytmusic-releases), where every
copy of the app looks for updates. This repository gets the same version as a tag.
On a Mac, where everyone builds their own, the app only says that there is newer source.

1. Raise the version in `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml`.
2. Write `docs/releases/<version>.md`. The app shows its first paragraph.
3. `cargo tauri build` in `src-tauri`, then commit and push.
4. `python scripts/publish-release.py` (`--dry-run` uploads nothing). About 11 minutes on
   a 170 KB/s upload.

`scripts/test-update.ps1` updates an older installed copy from inside the app and checks
that settings and history survive. Run it in a normal terminal.

**Back up `~/.ytmusic/updater.key`.** Installed copies only accept updates signed
with it. If it's lost, everyone has to install the next version by hand; if it
leaks, someone else can sign updates. It must never be committed.

## How it fits together

| File | Job |
| --- | --- |
| `src-tauri/src/lib.rs` | Commands the interface can call |
| `queue.rs` | Two workers, job states, stop and retry |
| `download.rs`, `convert.rs` | One job from start to finished file |
| `quality.rs` | The quality check; see [docs/quality-checker.md](docs/quality-checker.md) |
| `updates.rs` | Updates of the app itself |
| `source.rs`, `search.rs` | Reading links; searching |
| `naming.rs` | Title cleaning, artist/title split, Windows-safe names |
| `audio.rs`, `tags.rs` | FFmpeg and tag writing |
| `files.rs` | Placing files without ever replacing one |
| `tools.rs` | Bundled tools, yt-dlp updates |
| `proc.rs`, `proc/` | Child processes that end with the app, per system |
| `ui/` | Interface; no build step |

Data lives in `%LOCALAPPDATA%\com.peltekovski.ytmusic`, on a Mac in
`~/Library/Application Support/com.peltekovski.ytmusic`: `settings.json`,
`history.json` (video ID to file), and `tools\yt-dlp.exe`, the copy the app updates.

## Decisions

**yt-dlp has two copies.** The installed one is a spare. The app uses the copy in
its data folder and replaces that when the spare is newer or the copy is damaged.
An update is used only after its checksum matches and it starts.

**Search asks YouTube Music's website directly.** One reply (0.7 to 0.9 s) gives
artist, album, length and cover for 20 tracks; yt-dlp takes about 5 s per track.
The address is undocumented and will change some day. Then yt-dlp's own search
takes over with titles only, and `parse` in `search.rs` needs updating.

**A song tag is used only when it equals the video title.** A remix upload can be
tagged as the original song, which would lose the remix name.

**File names follow Windows' rules on a Mac too**, so a library can move to a PC or
a USB stick for CDJs.

**Numbers.** Two downloads at once: more gets throttled.
Path limit 259: Windows. M4A at 256 kbps when re-encoding: what Apple's store uses.
FLAC and WAV are 16-bit unless a lossless source has more.
YouTube audio measured at 130 to 160 kbps, hence MP3 V0 as the default.

**The converter reads originals and never changes them**, and saves to its own folder.
