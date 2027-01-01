#!/bin/sh
# Downloads the tools that go inside the Mac app into src-tauri/tools and checks
# each one's SHA-256. Run once before building, and again to bundle newer versions.
set -eu

# FFmpeg is pinned: that site's "latest" address sometimes lacks a file.
# To raise it, pick a release with both files on https://ffmpeg.martin-riedl.de
# and replace the address and the checksums.
case "$(uname -s) $(uname -m)" in
  "Darwin arm64")
    deno=aarch64-apple-darwin
    ffmpeg=https://ffmpeg.martin-riedl.de/download/macos/arm64/1795207104_9.1
    ffmpeg_sum=1f66e9a690a7f1c9e60b012379f8869c11818d1797f45b21dbb2f2564ba61ae1
    ffprobe_sum=6ef2df5f575042923a28537ab37adf936f28bf3e7b85de23a1447ed447ec1dbd ;;
  "Darwin x86_64")
    deno=x86_64-apple-darwin
    ffmpeg=https://ffmpeg.martin-riedl.de/download/macos/amd64/1795212433_9.1
    ffmpeg_sum=35b3d82cccc2c1d644d49d15f5e57eb913a08ef68f798042c90eecec62c51f1e
    ffprobe_sum=41ca7b7cba7992e33f1da3f1bf54db8ec103a4d387b1bfac3162062e8b1074ad ;;
  *) echo "This script is for a Mac. On Windows run scripts\\fetch-tools.ps1." >&2; exit 1 ;;
esac

dest="$(cd "$(dirname "$0")/../src-tauri" && pwd)/tools"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

get() { # url, name, expected SHA-256
  echo "Downloading $2"
  curl -fL --retry 3 --progress-bar -o "$work/$2" "$1"
  got="$(shasum -a 256 "$work/$2" | cut -d' ' -f1)"
  if [ -z "$3" ] || [ "$got" != "$3" ]; then
    echo "$2 checksum: expected=${3:-none found}, got=$got, from $1. Nothing was changed; try again later." >&2
    exit 1
  fi
}

ytdlp=https://github.com/yt-dlp/yt-dlp/releases/latest/download
denoland=https://github.com/denoland/deno/releases/latest/download
ytdlp_sum="$(curl -fsSL "$ytdlp/SHA2-256SUMS" | awk '$2 == "yt-dlp_macos" { print $1 }')"
deno_sum="$(curl -fsSL "$denoland/deno-$deno.zip.sha256sum" | grep -oE '[0-9a-fA-F]{64}' | head -1)"

get "$ytdlp/yt-dlp_macos" yt-dlp "$ytdlp_sum"
get "$denoland/deno-$deno.zip" deno.zip "$deno_sum"
get "$ffmpeg/ffmpeg.zip" ffmpeg.zip "$ffmpeg_sum"
get "$ffmpeg/ffprobe.zip" ffprobe.zip "$ffprobe_sum"
for z in deno ffmpeg ffprobe; do unzip -oq "$work/$z.zip" -d "$work/$z.d"; done

mkdir -p "$dest"
find "$dest" -type f -delete
cp "$work/yt-dlp" "$work/deno.d/deno" "$work/ffmpeg.d/ffmpeg" "$work/ffprobe.d/ffprobe" "$dest/"
chmod 755 "$dest"/*
# The app compares this with the copy it keeps up to date in its data folder.
"$dest/yt-dlp" --ignore-config --version > "$dest/yt-dlp.version"

echo "yt-dlp $(cat "$dest/yt-dlp.version")"
"$dest/deno" --version | head -1
"$dest/ffmpeg" -hide_banner -version | head -1
"$dest/ffprobe" -hide_banner -version | head -1
echo "Done. Tools are in $dest"
