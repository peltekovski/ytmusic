# How the quality check works

Lossy encoders drop the highest sounds first. The lower the bit rate, the lower
the frequency where the sound stops. Saving such a file again as 320 kbps or WAV
can't bring those sounds back, so the cut shows what the file was made from.

`src-tauri/src/quality.rs` decodes the file, takes the loud end (95th percentile)
of every 250 Hz band over the louder 70% of the track, and looks from 22 kHz down
for a fall of 15 dB within three bands.

## Where the numbers come from

25 FLAC files, evenly picked from a real DJ library, were encoded with the bundled
FFmpeg. Each result was then saved again as 320 kbps MP3 and as 16-bit WAV.
Where the cut was found, in kHz:

| Made from | Checked directly | Saved again as 320 MP3 | Saved again as WAV |
| --- | --- | --- | --- |
| MP3 128 | 16.5 to 17.25 | 16.25 to 17.25 | 16.0 to 17.25 |
| AAC 128 | 16.75 to 17.0 | 16.75 to 18.0 | 16.5 to 17.0 |
| MP3 160 | 17.5 to 18.0 | 17.0 to 18.0 | 17.25 to 17.75 |
| MP3 192 | 18.75 to 19.25 | 18.25 to 19.25 | 18.5 to 19.25, 1 none |
| MP3 256 | 19.5 to 19.75 | 19.25 to 19.75 | 19.25 to 19.75, 1 none |
| MP3 320 | 20.25 to 20.5 | 20.0 to 20.5 | 19.75 to 20.5 |
| Opus 130 (YouTube) | 20.75 | 20.25 to 20.75 | 19.75 to 20.75, 1 none |
| MP3 V0 | 16 of 25 none | 20.25 to 20.5 | 17 of 25 none |
| Lossless | 23 of 25 none | 20.25 to 20.5 | 21 of 25 none |

A fall of 15 dB was the smallest that left real lossless files alone (2 of 25
flagged; 10 dB flagged 7) and still caught every lossy group. The limits between
levels sit in the gaps of this table. Neighbouring levels overlap a little, so a
file one step below its claim is called unsure, not fake.

On 209 files of the same library: 6 were called fake, 6 unsure, 197 good.
Whether those 6 really are fakes isn't known.

## What it can't tell

- **YouTube against a real 320.** YouTube's Opus audio keeps sound up to 20 kHz,
  just like a 320 kbps MP3. The only hint left is the sample rate: 48 kHz for
  Opus, 44.1 kHz in shops and on CDs. Hence "Maybe YouTube". A YouTube file
  resampled to 44.1 kHz passes as good.
- **V0 or high AAC saved as FLAC or WAV** mostly passes as good.
- **Recordings without treble** (old, live, very soft) may be called fake or
  "Can't tell".

So files YTMusic downloads carry a note in the "encoded by" tag: YouTube, and the
bit rate and codec it sent. The checker trusts that note over its own guess. For
older downloads it looks in the history.
