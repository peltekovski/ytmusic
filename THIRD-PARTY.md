# What YTMusic uses

YTMusic's own code is under the [MIT licence](https://github.com/peltekovski/ytmusic/blob/main/LICENSE).
These separate programs are bundled with the app, unchanged, and run as they are:

| Program | Job | Licence | Source |
| --- | --- | --- | --- |
| yt-dlp | Downloads from YouTube | Unlicense; its packaged programs include GPLv3+ parts | https://github.com/yt-dlp/yt-dlp |
| FFmpeg, Windows | Converts audio | LGPL v3 | https://github.com/BtbN/FFmpeg-Builds, https://ffmpeg.org |
| FFmpeg, Mac | Converts audio | GPL v3 | https://ffmpeg.martin-riedl.de, https://ffmpeg.org |
| Deno | Runs the JavaScript yt-dlp needs | MIT | https://github.com/denoland/deno |

The app is built with [Tauri](https://tauri.app) and other Rust libraries under MIT,
Apache-2.0, BSD, ISC, Zlib, Unicode-3.0 and MPL-2.0 licences. `cargo metadata` in
`src-tauri` lists every one with its licence and source.

If you pass on an app you built yourself, pass these licences on too. For FFmpeg and
yt-dlp that includes saying where their source is, which this file does.

YTMusic isn't connected to YouTube or Google.
