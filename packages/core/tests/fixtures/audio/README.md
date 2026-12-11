# Generated audio evidence fixtures

These files contain 1.5 seconds of locally generated digital stereo silence.
They contain no third-party recording, composition, artwork, or personal data.
The synthetic audio and fixture tag data are dedicated to the public domain
under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/).
The generator remains covered by the repository's source-code license.

Generated on 2026-10-25 using FFmpeg 6.1.1 essentials from gyan.dev, downloaded
as a temporary development tool through
<https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1/ffmpeg-win32-x64.gz>
(WAV/AIFF/Vorbis/Opus rows regenerated 2026-10-31 with the same FFmpeg build).
No FFmpeg executable, codec library, Python runtime, or downloaded source audio
is distributed with these fixtures. FFmpeg successfully decoded every
FFmpeg-produced fixture to its null output after generation.

Run `node generate.ts /absolute/path/to/ffmpeg` with Node 24 to regenerate.
The generator records every encoder argument and writes explicit Vorbis comments
for the FLAC fixtures, including repeated `ARTIST` fields rather than a joined
artist display string. Different FFmpeg builds may produce different bytes.
FFmpeg cannot encode Monkey's Audio, so `ape-16-44100.ape` is a synthetic MAC
v3990 descriptor/header that Lofty 0.24.0 accepts for stream facts. The DSF
fixture is a minimal DSD container header; Lofty has no DSD reader, so probes
must remain unsupported.

| Fixture               | Actual stream                               | Encoder mode               |
| --------------------- | ------------------------------------------- | -------------------------- |
| `flac-16-44100.flac`  | FLAC, 16-bit, 44,100 Hz, stereo             | lossless                   |
| `flac-24-96000.flac`  | FLAC, 24-bit, 96,000 Hz, stereo             | lossless                   |
| `mp3-cbr.mp3`         | MPEG Layer III, 44,100 Hz, stereo           | libmp3lame 128 kbps CBR    |
| `mp3-vbr.mp3`         | MPEG Layer III, 44,100 Hz, stereo           | libmp3lame quality 4 VBR   |
| `aac.m4a`             | AAC LC in MP4, 44,100 Hz, stereo            | native AAC target 128 kbps |
| `alac.m4a`            | ALAC in MP4, 16-bit, 44,100 Hz, stereo      | lossless                   |
| `pcm-16-44100.wav`    | PCM in WAV, 16-bit, 44,100 Hz, stereo       | pcm_s16le                  |
| `pcm-16-44100.aiff`   | PCM in AIFF, 16-bit, 44,100 Hz, stereo      | pcm_s16be                  |
| `vorbis.ogg`          | Vorbis in Ogg, 44,100 Hz, stereo            | libvorbis quality 4        |
| `opus.opus`           | Opus in Ogg, 48,000 Hz, stereo              | libopus target 96 kbps     |
| `ape-16-44100.ape`    | APE header facts, 16-bit, 44,100 Hz, stereo | synthetic MAC v3990        |
| `dsd-unsupported.dsf` | DSF container marker only                   | unsupported by Lofty       |

Silence compresses very efficiently: the AAC target bitrate is not its measured
bitrate, and the MP3 VBR fixture deliberately uses the encoder's VBR mode even
though silence needs few bits. Do not infer codec or losslessness from bitrate.
Opus fixtures are encoded from 44,100 Hz silence but report the Opus stream rate
of 48,000 Hz. Tests create malformed, truncated, renamed and unsupported copies
in temporary directories rather than storing those variants here.

The MP3 CBR fixture's first MPEG frame declares 128 kbps. Its `Info` header
reports 59 frames and 25,076 stream bytes at 44,100 Hz (1,152 samples/frame),
giving approximately 1,541 ms and 130 kbps including stream headers. The
quality-4 fixture reports the same frame count and 6,344 stream bytes, giving
approximately 32 kbps. Lofty 0.24.0 documents `MpegProperties::audio_bitrate()`
in kbps and computes it from these header totals when available; the normalized
application field is bits/second. Tests therefore check the measured CBR rate
around 130,000 bits/second and the lower VBR-mode rate rather than requiring
the encoder's nominal 128,000 bits/second setting.

FLAC tags include Unicode titles, two artist values, composer, album artist,
track 3/7, disc 2/3, year 2026, ISRC `USAAA2600001`, and four distinct identities:

| Tag identity                      | Value                                  |
| --------------------------------- | -------------------------------------- |
| Recording (`MUSICBRAINZ_TRACKID`) | `11111111-1111-4111-8111-111111111111` |
| Release (`MUSICBRAINZ_ALBUMID`)   | `22222222-2222-4222-8222-222222222222` |
| Release group                     | `33333333-3333-4333-8333-333333333333` |
| Release track                     | `44444444-4444-4444-8444-444444444444` |

SHA-256 of the committed generated files:

```text
b726eb93472677562c8780c37abdc4e34eba88fabe1f63af3c5ec6300ab7c72c  aac.m4a
6aa82bd4a233c798a6e3170b51af7990da7979f770babb530b76f4283f8aae36  alac.m4a
6579b0e1461075dc8f22dbef03958c4b4eee6706450a09218e8549c1229731b0  ape-16-44100.ape
4f1df4beb9c73d6f763dcfcab68193209147c3d796736549d76ad6ed86202bfc  dsd-unsupported.dsf
7a5cc81aeea27935cf477fb1b763b035fa226ea3bc310efe967d040ffc11ce46  flac-16-44100.flac
f262ae2192db8dc431733933523595e2c6af83b6e20b1937132eea525151e605  flac-24-96000.flac
42e32f527a0e9c561380fea43c507e83e93f2d14bdbd0bdf438fd8c8d42dc5d1  mp3-cbr.mp3
08d850b41b8e7d93387b54e0b11f6f9bbe13552b8d6683a46c54a887cf5de8e6  mp3-vbr.mp3
2427c133081869f22b2b25cc06e9f47d8472f8d423bce20d51c2052de5c7a7ab  opus.opus
98b5046b52b267594449f5ec6356a95850a465c67304010115b4a6fd2b59a90d  pcm-16-44100.aiff
787074ebe44a43ab57ac1a5bd0052168388d0c05178d8ed6108511fac57822c3  pcm-16-44100.wav
be63430a019e916e639881ce4a1de2745d37632c08a4d48e129e05724d249580  vorbis.ogg
```
